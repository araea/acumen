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
  const MAIN_TABS = ['home', 'installed', 'memory', 'jobs', 'settings'];
  const TAB_IDS = ['home','installed','memory','available','updates','jobs','recovery','config','settings','appearance','logs','audit','migrate','backups','ambient','oai'];
  const store = {
    tab: TAB_IDS.includes(qTab) ? qTab : 'home', query: '', data: null, drafts: {}, sheet: null, help: null, busy: 0,
    doctor: null, polls: null, deepOpened: false, receipts: null, receiptsError: '', failedReceipts: null, failedError: '',
    lastReconcile: '', tasks: null, tasksError: '', jobs: null, jobsError: '', jobsFilter: 'all', jobsSummary: null, panelSeq: 0,
    focusReturn: null,
    settingsTab: 'general', settings: null, settingsForm: null, settingsInitial: '', settingsError: '', settingsBackup: null, scopeQuick: 'all', dirIndex: {}, dirAt: 0, dirLoading: false,
    backups: null, backupsError: '', backupDetail: null, backupDetailError: '', backupsBusy: false,
    logsData: null, logsError: '', logQuery: '', logLevel: '', logFile: '', logFollow: true, logUserPaused: false, logsAway: 0, logsBusy: false,
    logsMode: 'system', eventsData: null, eventsError: '', eventsBusy: false, eventsFilter: 'all', eventsQuery: '', eventsGroup: '', eventsPlatform: '', eventsFollow: true, eventsUserPaused: false, eventsAway: 0, eventStream: null, eventStreamOn: false, eventRenderLimit: 200, eventFlushTimer: null,
    auditData: null, auditError: '', auditQuery: '', auditBusy: false,
    migrateData: null, migrateVerify: null, migrateError: '', migrateBusy: false,
    sectionFilter: 'all', quickFilter: 'all', sorts: { installed: 'default', available: 'default', config: 'default' }, fieldErrors: {},
    logStream: null, logStreamOn: false, powerConfirm: '', powerBusy: false,
    ambientData: null, ambientError: '', ambientBusy: false, ambientTab: 'files',
    oaiData: null, oaiError: '', oaiResult: null, oaiBusy: false, oaiTab: 'providers', oaiRoom: null, oaiRoomLoading: false, oaiRoomError: '', oaiRoomEdit: null, oaiRoomOriginal: '', gallery: {}, galleryBusy: '', galleryProgress: '', photoReturn: null, stickerQuery: '', stickerBusy: '', stickerProgress: '',
    mem: { q: '', group: '', user: '', kind: 'all', range: 'all', sinceDay: '', untilDay: '', groups: null, users: [], facetsError: '', index: null, results: null, hasMore: false, relaxed: false, elapsed: 0, loading: false, loadingMore: false, error: '', expanded: null, contexts: {}, contextLoading: '', seq: 0, searchTimer: null, pollTimer: null, activeIdx: -1, usersLoading: false, lastQuery: '', termsEmpty: false },
    lastSig: '', lastTab: '', connError: '', booted: false, renderCount: 0, dataRev: 0, chromeCache: {},
    failedDismissed: [], unverifiedReceipts: [], failFilter: 'all', receiptBusy: '', stateEtag: '', stateFetching: false, recoverySeq: 0, tasksExpanded: false, recoveryPrefetching: false, recoveryLoadedAt: 0, jobsLimit: 24, failedDismissedOpen: false, unverifiedOpen: false, confirmResolver: null, logStick: true, logFilterSig: '', pageCache: new Map(), openDetails: new Set(),
  };
  const FORM_TABS = ['config','settings','appearance','logs','audit','migrate','backups','ambient','oai','memory'];
  const PAGE_PARENT = { available: 'installed', config: 'installed', oai: 'installed', ambient: 'installed', appearance: 'settings', updates: 'settings', recovery: 'settings', logs: 'settings', audit: 'settings', migrate: 'settings', backups: 'settings' };
  const pageParentTab = (tab) => PAGE_PARENT[tab] || (MAIN_TABS.includes(tab) ? tab : 'home');
  store.tabStack = [store.tab];
  const currentBackTab = () => {
    const stack = store.tabStack || [];
    const cur = store.tab;
    if (stack.length > 1 && stack[stack.length - 2] !== cur) return stack[stack.length - 2];
    const parent = pageParentTab(cur);
    return parent !== cur ? parent : null;
  };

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
  // 按普通用户想完成的事来分类：所有页面（已安装/可获取/配置/帮助/面板）共用同一口径。
  const SECTION_ORDER = ['ai', 'chat', 'group', 'media', 'feed', 'system'];
  const SECTION_LABEL = { ai: 'AI 智能', chat: '群聊互动', group: '群聊管理', media: '图片与视频', feed: '资讯与提醒', system: '系统与工具' };
  const SECTION_ICON = { ai: 'sparkle', chat: 'chat', group: 'user', media: 'photo', feed: 'bell', system: 'grid' };
  const SECTION_DESC = {
    ai: 'AI 房间与模型供应商', chat: '陪聊、点歌、复读与表情玩法',
    group: '迎新守规、清理头衔、自动回复与群聊统计', media: '图片、视频、二维码、截图与词云',
    feed: 'AI 资讯与直播开播提醒', system: '消息、帮助与业务小工具',
  };
  const SECTION_BY_ID = {
    ai_news: 'feed', ambient: 'chat', anti_recall: 'group', autoreply: 'group', channel_info: 'system', echo: 'system',
    essence: 'group', gif: 'media', gles: 'system', group_title: 'group', help: 'system', image_split: 'media',
    keyword_guard: 'group', live_remind: 'feed', lurker: 'group', markdown: 'media', media: 'media', oai: 'ai',
    qr_scan: 'media', recall: 'chat', repeater: 'chat', song: 'chat', stats: 'group', sticker: 'chat',
    video_parse: 'media', webshot: 'media', welcome: 'group', wordcloud: 'media',
  };
  const PERM_LABELS = {
    send_message: '发送群聊和私聊消息', send_file: '发送图片与文件', message_read: '读取收到的消息',
    member_read: '读取群成员信息', history_read: '检索历史聊天记录', group_action: '执行群管理动作（禁言、改头衔等）',
    recall_message: '撤回消息', broadcast: '主动发送通知', schedule: '定时执行任务', matcher: '按关键词自动响应消息',
    service: '向其他插件提供能力', kv: '保存自己的运行数据', log: '写入运行日志', network: '访问外部网络',
    screenshot: '截取网页画面', notify: '发送系统通知', satori_read: '读取平台账号信息',
    command_proxy: '代为执行指令', plugin_admin: '管理插件', config_read: '读取配置', config_write: '写入配置',
  };
  const permHuman = (p) => PERM_LABELS[p] || '其他能力';
  function recentPlugins() {
    try { const list = JSON.parse(localStorage.getItem('acumen_recent') || '[]'); return Array.isArray(list) ? list.filter((x) => x && x.id) : []; } catch { return []; }
  }
  function touchRecentPlugin(id, context = {}) {
    if (!id) return;
    try {
      const list = recentPlugins().filter((x) => x.id !== id);
      list.unshift({ id, at: Date.now(), ...context });
      localStorage.setItem('acumen_recent', JSON.stringify(list.slice(0, 8)));
    } catch {}
  }
  function recentTimeLabel(at) {
    const d = Date.now() - Number(at || 0);
    if (d < 60000) return '刚刚'; if (d < 3600000) return Math.floor(d / 60000) + ' 分钟前';
    if (d < 86400000) return Math.floor(d / 3600000) + ' 小时前'; return Math.floor(d / 86400000) + ' 天前';
  }
  const PANEL_PLUGIN_IDS = new Set(['ai_news','ambient','anti_recall','autoreply','channel_info','essence','gles','group_title','keyword_guard','live_remind','lurker','oai','stats','sticker','welcome']);
  const pluginSection = (p) => { const id = p && p.id; const s = p && p.section; return SECTION_BY_ID[id] || (SECTION_LABEL[s] ? s : 'system'); };
  const sectionLabel = (key) => SECTION_LABEL[key] || '其他';
  const sectionDesc = (key) => SECTION_DESC[key] || '按想完成的事来筛选，分类在所有页面保持一致';
  const helpSection = (f) => { const id = f && f.id; const s = f && f.section; return SECTION_BY_ID[id] || (SECTION_LABEL[s] ? s : 'system'); };
  const pluginHasPanels = (p) => ((p.panels || []).length > 0) || (p.panels === undefined && PANEL_PLUGIN_IDS.has(p.id));
  const pluginHasErrors = (p) => (p.features || []).some((f) => (f.config_errors || []).length);
  const pluginAllDisabled = (p) => (p.features || []).length > 0 && !(p.features || []).some((f) => f.enabled);
  const pluginUpdatable = (p) => !!(store.data && updateEntries().some(({ pkg }) => pkg.id === p.id));
  function catalogSection(e) { const id = e && e.id; const s = e && e.section; return SECTION_BY_ID[id] || (SECTION_LABEL[s] ? s : 'system'); }
  function catalogPanelsCount(e) { return e && typeof e.panel_count === 'number' ? e.panel_count : (PANEL_PLUGIN_IDS.has(e && e.id) ? 1 : 0); }
  const fmtSize = (n) => { n = Number(n || 0); if (n > 1048576) return (n / 1048576).toFixed(1) + ' MB'; if (n > 1024) return (n / 1024).toFixed(0) + ' KB'; return n + ' B'; };
  const fmtUptime = (s) => { s = Number(s || 0); if (s < 60) return s + ' 秒'; if (s < 3600) return Math.floor(s / 60) + ' 分钟'; if (s < 86400) return Math.floor(s / 3600) + ' 小时 ' + Math.floor((s % 3600) / 60) + ' 分'; return Math.floor(s / 86400) + ' 天 ' + Math.floor((s % 86400) / 3600) + ' 小时'; };
  const p2 = (n) => String(n).padStart(2, '0');
  const fmtWhen = (sec) => { const n = Number(sec || 0); if (!n) return '—'; if (n <= 1) return '即将运行'; const d = new Date(n * 1000); if (Number.isNaN(d.getTime())) return '—'; return p2(d.getMonth() + 1) + '/' + p2(d.getDate()) + ' ' + p2(d.getHours()) + ':' + p2(d.getMinutes()); };
  // 连接是否在线：以宿主事件流 / 连接快照为准；兼容旧宿主仅 online=true 的情况。
  const connLive = (c) => !!(c && (c.connected || c.events_live || c.online));
  const fmtEvery = (sec) => { let s = Number(sec || 0); if (!s) return '—'; if (s < 60) return '每 ' + s + ' 秒'; if (s < 3600) return '每 ' + (Math.round(s / 60 * 10) / 10) + ' 分钟'; if (s < 86400) return '每 ' + (Math.round(s / 3600 * 10) / 10) + ' 小时'; return '每 ' + (Math.round(s / 86400 * 10) / 10) + ' 天'; };

  /* ==================== 外观与主题 ====================
     shadcn/ui 语义令牌引擎：基底色板 + 强调色 → 整套背景/前景令牌；
     配色缓存写进 localStorage，首帧由 index.html 的脚本直接贴回，不闪默认色。 */
  const APPEARANCE_KEY = 'acumen.appearance.v1';
  const THEME_ENGINE = 5;
  const THEME_DEFAULT = { seed: '#18181b', variant: 'tonal', paper: 'white', mode: 'system', contrast: 'system' };
  const THEME_SEEDS = [['#18181b', '玄墨'], ['#10b981', '翡翠'], ['#3b82f6', '湛蓝'], ['#8b5cf6', '鸢尾'], ['#e11d48', '绯红']];
  const THEME_VARIANTS = [['fidelity', '鲜明', '保留高饱和强调色'], ['tonal', '平衡', '降低彩度，日常耐看'], ['neutral', '克制', '近乎单色，只把颜色留给状态']];
  const PAPER_TONES = [['white', 'Neutral', '中性锌灰 · 百搭默认'], ['cream', 'Stone', '暖石基底 · 久读舒适'], ['fog', 'Slate', '冷板岩基底 · 专注冷静']];
  const THEME_MODES = [['system', '跟随系统', 'auto'], ['light', '浅色', 'sun'], ['dark', '深色', 'moon']];
  const THEME_CONTRASTS = [['system', '跟随系统'], ['high', '增强对比度']];
  const SCALES = [[1, '标准'], [1.125, '大'], [1.25, '特大']];
  const READING_LINES = [['compact', '紧凑', 1.52], ['standard', '标准', 1.66], ['relaxed', '舒展', 1.84]];
  const READING_WIDTHS = [['narrow', '窄', 980], ['standard', '适中', 1180], ['wide', '宽', 1340]];
  const THEME_BASE_SURFACE = { light: '#fafafa', dark: '#09090b' };
  let themePreview = (params.get('theme') === 'dark' || params.get('theme') === 'light') ? params.get('theme') : '';

  const appearance = {
    engine: null,
    picked: [],
    queue: Promise.resolve(),
    syncTimer: 0,
    stored() { try { return JSON.parse(localStorage.getItem(APPEARANCE_KEY) || 'null') || {}; } catch { return {}; } },
    prefs() { return this.normalizePrefs({ ...THEME_DEFAULT, ...(this.stored().prefs || {}) }); },
    scale() { const v = Number(this.stored().scale); return Number.isFinite(v) && v > 0 ? v : 1; },
    reading() {
      const r = this.stored().reading || {};
      const line = READING_LINES.some((x) => x[0] === r.line) ? r.line : 'standard';
      const width = READING_WIDTHS.some((x) => x[0] === r.width) ? r.width : 'standard';
      return { line, width };
    },
    isDefaultPalette(p) {
      return p.seed === THEME_DEFAULT.seed && p.variant === THEME_DEFAULT.variant && p.paper === THEME_DEFAULT.paper && p.contrast === 'system';
    },
    load() {
      if (this.engine) return Promise.resolve(this.engine);
      if (window.ZwTheme) return Promise.resolve((this.engine = window.ZwTheme));
      return new Promise((resolve, reject) => {
        const script = document.createElement('script');
        script.src = '/theme.js';
        script.onload = () => window.ZwTheme ? resolve((this.engine = window.ZwTheme)) : reject(new Error('配色引擎没有准备好'));
        script.onerror = () => reject(new Error('配色引擎加载失败，请刷新页面重试'));
        document.head.append(script);
      });
    },
    resolvedDark(prefs = this.prefs()) {
      const mode = themePreview || prefs.mode || 'system';
      return mode === 'dark' || (mode !== 'light' && matchMedia('(prefers-color-scheme: dark)').matches);
    },
    normalizePrefs(p) {
      const seed = /^#[0-9a-f]{6}$/i.test(p.seed || '') ? p.seed.toLowerCase() : THEME_DEFAULT.seed;
      const variantRaw = ['vibrant', 'expressive'].includes(p.variant) ? 'fidelity' : p.variant === 'monochrome' ? 'neutral' : p.variant;
      const variant = THEME_VARIANTS.some((x) => x[0] === variantRaw) ? variantRaw : THEME_DEFAULT.variant;
      let paper = PAPER_TONES.some((x) => x[0] === p.paper) ? p.paper : THEME_DEFAULT.paper;
      let useSeed = seed, useVariant = variant;
      if (!p.paper && seed === '#5346c7' && variant === 'fidelity') { useSeed = THEME_DEFAULT.seed; useVariant = THEME_DEFAULT.variant; paper = THEME_DEFAULT.paper; }
      if ((!p.paper || p.paper === 'white') && seed === '#4b5563' && variant === 'tonal') useSeed = THEME_DEFAULT.seed;
      return {
        seed: useSeed,
        variant: useVariant,
        paper,
        mode: THEME_MODES.some((x) => x[0] === p.mode) ? p.mode : THEME_DEFAULT.mode,
        contrast: (p.contrast === 'high' || p.contrast === 'medium') ? 'high' : 'system',
      };
    },
    set(change, options) {
      const run = this.queue.then(() => this.commit(change, options));
      this.queue = run.catch(() => {});
      return run;
    },
    async commit(change, { sync = true } = {}) {
      const stored = this.stored();
      const prefs = this.normalizePrefs({ ...THEME_DEFAULT, ...(stored.prefs || {}), ...change });
      let css = '', surface = null;
      if (!this.isDefaultPalette(prefs)) {
        const engine = await this.load();
        const built = engine.build(prefs);
        css = built.css; surface = built.surface;
      }
      const next = { ...stored, prefs, css, surface, engine: THEME_ENGINE };
      this.write(next);
      this.apply(next);
      if (sync) this.push(prefs);
    },
    setMode(mode, { sync = true } = {}) {
      const stored = this.stored();
      const prefs = this.normalizePrefs({ ...THEME_DEFAULT, ...(stored.prefs || {}), mode: mode === 'dark' ? 'dark' : 'light' });
      const next = { ...stored, prefs, engine: THEME_ENGINE };
      this.write(next);
      this.apply(next);
      if (sync) this.push(prefs);
      return next;
    },
    setScale(scale) {
      this.queue = this.queue.then(() => {
        const v = Number(scale) || 1;
        const next = { ...this.stored(), scale: v, engine: THEME_ENGINE };
        this.write(next); this.apply(next);
      });
      return this.queue;
    },
    setReading(patch) {
      this.queue = this.queue.then(() => {
        const stored = this.stored();
        const reading = { ...this.reading(), ...patch };
        const next = { ...stored, reading, engine: THEME_ENGINE };
        this.write(next); this.apply(next);
      });
      return this.queue;
    },
    write(value) { try { localStorage.setItem(APPEARANCE_KEY, JSON.stringify(value)); } catch {} },
    apply(stored) {
      stored = stored || this.stored();
      const prefs = this.normalizePrefs({ ...THEME_DEFAULT, ...(stored.prefs || {}) });
      const css = stored.engine === THEME_ENGINE ? (stored.css || '') : '';
      let sheet = $('#zw-theme');
      if (css) {
        if (!sheet) { sheet = document.createElement('style'); sheet.id = 'zw-theme'; document.head.appendChild(sheet); }
        if (sheet.textContent !== css) sheet.textContent = css;
      } else if (sheet) sheet.remove();
      const dark = this.resolvedDark(prefs);
      root.dataset.theme = dark ? 'dark' : 'light';
      root.dataset.paper = prefs.paper;
      root.dataset.style = prefs.variant;
      if (prefs.contrast === 'high') root.dataset.contrast = 'high'; else delete root.dataset.contrast;
      const scale = Number(stored.scale) || 1;
      root.style.fontSize = scale && scale !== 1 ? (scale * 100) + '%' : '';
      const reading = this.reading();
      const line = (READING_LINES.find((x) => x[0] === reading.line) || READING_LINES[1])[2];
      const width = (READING_WIDTHS.find((x) => x[0] === reading.width) || READING_WIDTHS[1])[2];
      root.style.setProperty('--zw-reading-line', String(line));
      root.style.setProperty('--zw-content-max', width + 'px');
      root.dataset.readingLine = reading.line;
      root.dataset.readingWidth = reading.width;
      const surface = (stored.engine === THEME_ENGINE && stored.surface) ? stored.surface : THEME_BASE_SURFACE;
      document.querySelectorAll('meta[name=theme-color]').forEach((meta) => {
        meta.content = dark ? surface.dark : surface.light;
        meta.media = 'all';
      });
      document.dispatchEvent(new CustomEvent('acumen:appearance'));
    },
    async engineReady() {
      return this.load();
    },
    summary() {
      const prefs = this.prefs();
      const paper = (PAPER_TONES.find((x) => x[0] === prefs.paper) || PAPER_TONES[0])[1];
      const seed = (THEME_SEEDS.find((x) => x[0] === prefs.seed) || [prefs.seed, prefs.seed.toUpperCase()])[1];
      const variant = (THEME_VARIANTS.find((x) => x[0] === prefs.variant) || ['', '柔和'])[1];
      const mode = (THEME_MODES.find((x) => x[0] === prefs.mode) || ['', '跟随系统'])[1];
      const scale = (SCALES.find((x) => x[0] === this.scale()) || ['', '标准'])[1];
      return paper + ' · ' + seed + ' · ' + variant + ' · ' + (mode === '跟随系统' ? '明暗跟随系统' : mode) + ' · 字号' + scale;
    },
    push(prefs) {
      clearTimeout(this.syncTimer);
      this.syncTimer = setTimeout(async () => {
        try { await api('/api/theme', { method: 'POST', body: prefs }); }
        catch (e) { if (!/404|not found/i.test(String(e && e.message || e))) { /* 仅本机可用时保持静默 */ } }
      }, 600);
    },
    async pull() {
      let changed = false;
      try {
        const remote = await api('/api/theme');
        if (!remote || typeof remote !== 'object' || !remote.seed) return;
        const wanted = this.normalizePrefs(remote);
        const local = this.prefs();
        if (!Object.keys(THEME_DEFAULT).every((k) => wanted[k] === local[k])) { await this.set(wanted, { sync: false }).catch(() => {}); changed = true; }
        else await this.refresh();
      } catch {}
      await this.refresh();
      if (changed && store.tab === 'appearance') render(true);
    },
    refresh() {
      const stored = this.stored();
      if (!stored.prefs || stored.engine === THEME_ENGINE) return;
      return this.set({}, { sync: false }).catch(() => {});
    },
    async pickImage(input) {
      const file = input.files && input.files[0];
      input.value = '';
      if (!file) return;
      const engine = await this.load();
      let bitmap;
      try { bitmap = await createImageBitmap(file); } catch { toast('这张图片打不开，换一张试试', true); return; }
      const side = 128;
      const ratio = Math.min(1, side / Math.max(bitmap.width, bitmap.height));
      const canvas = document.createElement('canvas');
      canvas.width = Math.max(1, Math.round(bitmap.width * ratio));
      canvas.height = Math.max(1, Math.round(bitmap.height * ratio));
      const ctx = canvas.getContext('2d', { willReadFrequently: true });
      ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
      bitmap.close && bitmap.close();
      const colors = engine.fromImage(ctx.getImageData(0, 0, canvas.width, canvas.height).data, 4);
      if (!colors.length) { toast('这张图里取不出像样的颜色，换一张色彩多一点的', true); return; }
      this.picked = colors;
      await this.set({ seed: colors[0] }, { sync: true });
      if (store.tab === 'appearance') render(true);
      toast('已从图中取到 ' + colors.length + ' 种颜色');
    },
  };
  function themePreference() { return appearance.prefs().mode; }
  function applyFontScale(scale) {
    const map = { standard: 1, large: 1.125, xlarge: 1.25 };
    return appearance.setScale(typeof scale === 'number' ? scale : (map[scale] || 1));
  }
  function syncAppearanceLive() {
    if (store.tab !== 'appearance') return;
    const prefs = appearance.prefs();
    const scale = appearance.scale();
    const reading = appearance.reading();
    const sum = $('#appearance-summary');
    if (sum) { const text = appearance.summary(); if (sum.textContent !== text) sum.textContent = text; }
    const lookSpan = document.querySelector('#appearance .look-row .look-lines span');
    if (lookSpan) {
      const lineVal = (READING_LINES.find((x) => x[0] === reading.line) || READING_LINES[1])[2];
      const text = '正文 ' + Math.round(14 * scale) + 'px · 行距 ' + lineVal + ' · 对比度自动达标';
      if (lookSpan.textContent !== text) lookSpan.textContent = text;
    }
    if (appearance.engine) {
      document.querySelectorAll('#appearance .variant').forEach((v) => {
        const id = v.dataset.variantSample;
        const sample = appearance.engine.sample(prefs.seed, id);
        v.style.setProperty('--_a', sample.primary);
        v.style.setProperty('--_b', sample.secondary);
        v.style.setProperty('--_c', sample.tertiary);
      });
    }
    const hexEl = $('#seed-custom-hex');
    if (hexEl) hexEl.textContent = THEME_SEEDS.some(([h]) => h === prefs.seed) ? '' : prefs.seed.toUpperCase();
  }
  function applyTheme() { appearance.apply(); }
  document.addEventListener('acumen:appearance', syncThemeToggle);
  appearance.apply();
  syncThemeToggle();
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => { if (!themePreview && appearance.prefs().mode === 'system') appearance.apply(); });

  const splitList = (text) => String(text || '').split(/[\n,，;；]+/).map((x) => x.trim()).filter(Boolean);
  const uniq = (list) => { const out = []; for (const x of list) if (x && !out.includes(x)) out.push(x); return out; };
  const pretty = (v) => { try { return JSON.stringify(v, null, 2); } catch { return String(v ?? ''); } };
  const lines = (list) => (list || []).join('\n');
  const setText = (el, text) => { if (el && el.textContent !== text) el.textContent = text; };
  const setHidden = (el, hidden) => { if (el && el.hidden !== hidden) el.hidden = hidden; };
  const setCls = (el, name, on) => { if (el && el.classList.contains(name) !== on) el.classList.toggle(name, on); };
  const dkeyAttr = (key, open = null) => ' data-dkey="' + esc(key) + '"' + ((open === null ? store.openDetails.has(key) : open) ? ' open' : '');
  function setShellInert(on) {
    const shell = document.querySelector('.app-shell');
    if (shell) { try { shell.inert = on; } catch { shell.toggleAttribute('inert', on); } }
  }

  $('#confirm-ok').addEventListener('click', () => settleConfirm(true));
  $('#confirm-cancel').addEventListener('click', () => settleConfirm(false));
  $('#confirm-scrim').addEventListener('click', () => settleConfirm(false));
  let progressTimer = 0;
  function setBusy(delta) {
    store.busy = Math.max(0, store.busy + delta);
    $('#busy').hidden = store.busy === 0;
    const bar = $('#progress');
    clearTimeout(progressTimer);
    if (store.busy > 0) progressTimer = setTimeout(() => { const b = $('#progress'); if (b && store.busy > 0) b.hidden = false; }, 160);
    else if (bar) bar.hidden = true;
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
  const hostStatusEls = () => document.querySelectorAll('#host-status, [data-host-status]');
  const connDotEls = () => document.querySelectorAll('#conn-dot, [data-conn-dot]');
  function setHostStatus(text) {
    hostStatusEls().forEach((el) => { if (el.textContent !== text) el.textContent = text; });
  }
  function setConnState(state) {
    connDotEls().forEach((dot) => { if (dot.dataset.state !== state) dot.dataset.state = state; });
  }
  function renderTopStatus() {
    const d = store.data;
    if (!d) {
      setHostStatus(token ? '宿主未连接' : '缺少访问口令（用控制台 URL 打开）');
      setConnState(token ? 'error' : '');
      return;
    }
    const conns = (d.satori && d.satori.connections) || [];
    const online = conns.filter(connLive).length;
    const statusText = online ? online + ' 个账号在线' : d.host.satori_accounts === 0 ? '待添加账号' : '等待连接';
    const titleText = '实例目录：' + (d.host.instance_root || '');
    hostStatusEls().forEach((el) => {
      if (el.textContent !== statusText) el.textContent = statusText;
      if (el.title !== titleText) el.title = titleText;
    });
    setConnState(online ? 'online' : 'offline');
  }
  function setBadgeFace(btn, label) {
    if (!btn) return;
    const only = btn.childElementCount === 1 ? btn.firstElementChild : null;
    if (only && only.classList.contains('badge-face') && only.textContent === label) return;
    btn.textContent = '';
    if (!label) return;
    const span = document.createElement('span');
    span.className = 'badge-face';
    span.textContent = label;
    btn.appendChild(span);
  }
  function updateBadges() {
    const d = store.data; if (!d) return;
    const installed = d.plugins.length;
    const bi = $('#badge-installed'); setText(bi, String(installed)); setCls(bi, 'show', installed > 0);
    const updates = updateEntries().length;
    const bu = $('#badge-updates'); setText(bu, String(updates)); setCls(bu, 'show', updates > 0); setHidden(bu, updates === 0);
    const unresolved = Number((d.receipts_summary && d.receipts_summary.unresolved) || 0);
    const bun = $('#badge-unresolved');
    if (bun) {
      bun.classList.remove('err-badge');
      setBadgeFace(bun, unresolved > 0 ? '核对中 ' + unresolved : '');
      bun.title = unresolved > 0 ? unresolved + ' 条消息正在自动核对发送结果，通常几秒内完成，无需你确认' : '';
      bun.setAttribute('aria-label', unresolved > 0 ? '正在自动核对的发送记录 ' + unresolved + ' 条，点击查看或停止提醒' : '没有核对中的发送记录');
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
      setBadgeFace(bf, failed ? '未送达 ' + failed : '');
      bf.title = failed ? failed + ' 条消息发送失败，点开查看原因与处理' : '';
      bf.setAttribute('aria-label', failed ? '发送失败 ' + failed + ' 条，点击查看原因与处理' : '没有发送失败的消息');
      setCls(bf, 'err-badge', failed > 0);
      setHidden(bf, failed === 0);
    }
    document.querySelectorAll('.brand-status-row').forEach((srow) => srow.classList.toggle('has-alert', unresolved > 0 || failed > 0));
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
    bits.push('<span class="chip ' + (f.running ? 'ok' : 'outline') + '"><span class="dot"></span>' + (f.running ? '运行中' : '休眠待命') + '</span>');
    if ((f.config_errors || []).length) bits.push('<span class="chip err">配置有误</span>');
    return bits.join('');
  }
  function matchesText(hay, query) {
    if (!query) return true;
    const q = query.toLowerCase().trim();
    if (!q) return true;
    return String(hay || '').toLowerCase().includes(q);
  }
  function accountAvatarSrc(c) {
    if (!c || !c.avatar) return '';
    const login = c.login_id || '';
    if (!login) return '';
    const q = 'login_id=' + encodeURIComponent(login) + '&v=' + encodeURIComponent(String(c.avatar).length + ':' + String(c.connected_at || ''));
    return '/api/avatar?' + q + (token ? '&t=' + encodeURIComponent(token) : '');
  }
  const workspace = createWorkspace({ store, esc, pluginSection, sectionLabel, pluginHasErrors, pluginAllDisabled,
    updateEntries, recentPlugins, installedForEntry, pluginListSort, proTerms, proNfkc, fmtUptime, fmtSize, platformName, fmtWhen, avatarSrc: accountAvatarSrc });

  function pluginSearchText(p) {
    return [p.id, p.display_name, p.summary, p.tagline, (p.keywords || []).join(' '), p.help_text, (p.commands || []).map((c) => c.name + ' ' + (c.aliases || []).join(' ')).join(' ')].join(' ');
  }
  function pluginListSort(tab, items) {
    const sort = (store.sorts && store.sorts[tab]) || 'default';
    const rec = sort === 'recent' ? new Map(recentPlugins().map((x, i) => [x.id, { rank: i }])) : null;
    const rankCmp = (a, b) => ((a.rank ?? 50) - (b.rank ?? 50)) || String(a.display_name || a.id).localeCompare(String(b.display_name || b.id), 'zh');
    const byName = (a, b) => String(a.display_name || a.id).localeCompare(String(b.display_name || b.id), 'zh');
    const tables = {
      installed: {
        default: rankCmp,
        name: byName,
        status: (a, b) => (Number(pluginHasErrors(a)) - Number(pluginHasErrors(b))) || (Number(pluginAllDisabled(a)) - Number(pluginAllDisabled(b))) || rankCmp(a, b),
        recent: (a, b) => {
          const ra = rec.get(a.id), rb = rec.get(b.id);
          if (ra && rb) return (ra.rank - rb.rank) || rankCmp(a, b);
          if (ra) return -1; if (rb) return 1;
          return (Number(b.installed_at || 0) - Number(a.installed_at || 0)) || rankCmp(a, b);
        },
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
    const sectionBtns = [['all', '全部'], ...SECTION_ORDER.filter((k) => sectionCounts[k]).map((k) => [k, sectionLabel(k)])].map(([key, label]) =>
      '<button class="filter-chip' + (section === key ? ' active' : '') + '" type="button" aria-pressed="' + (section === key) + '" data-action="section-filter" data-section="' + key + '" title="' + esc(key === 'all' ? '查看全部功能' : sectionDesc(key)) + '"><span>' + esc(label) + '</span></button>').join('');
    const quickBtns = quickDefs.map((d) =>
      '<button class="quick-chip' + (quick === d.key ? ' active' : '') + '" type="button" aria-pressed="' + (quick === d.key) + '" data-action="quick-filter" data-quick="' + d.key + '"><span>' + esc(d.label) + '</span></button>').join('');
    const sortOpts = sortOptions.map(([value, label]) => '<option value="' + value + '"' + (sort === value ? ' selected' : '') + '>' + esc(label) + '</option>').join('');
    const active = section !== 'all' || quick !== 'all' || !!String(store.query || '').trim();
    const selected = [section !== 'all' && sectionLabel(section), quick !== 'all' && quickDefs.find(d => d.key === quick)?.label].filter(Boolean);
    const expanded = store.tab === tab && document.querySelector('.filter-options[open]') && store.lastTab === tab;
    const sortLabel = (sortOptions.find(([value]) => value === sort) || [null, ''])[1];
    const selectedWithSort = selected.concat(sort !== 'default' && sortLabel ? [sortLabel] : []);
    const summaryHint = selectedWithSort.length ? selectedWithSort.join(' · ') : (String(store.query || '').trim() ? '搜索 “' + store.query.trim() + '”' : '全部用途 · 全部状态 · ' + (sortLabel || '默认排序'));
    return '<div class="filter-panel"><details class="filter-options"' + (expanded ? ' open' : '') + '>' +
      '<summary><span class="filter-lead"><span class="filter-mark">' + workspace.svg('filter') + '</span>' +
      '<span class="filter-label"><b>筛选与排序</b><small>' + esc(summaryHint) + '</small></span></span>' +
      '<span class="filter-total-badge" role="status" aria-live="polite">' + shown + ' 项</span>' +
      '<span class="filter-chevron" aria-hidden="true">' + workspace.svg('next') + '</span></summary>' +
      '<div class="filter-body">' +
      '<div class="filter-block"><div class="filter-head"><span class="filter-title">按用途</span></div>' +
      '<div class="filter-grid" role="group" aria-label="按用途筛选">' + sectionBtns + '</div></div>' +
      '<div class="filter-block"><div class="filter-head"><span class="filter-title">快速筛选</span></div>' +
      '<div class="quick-grid" role="group" aria-label="快捷筛选">' + quickBtns + '</div></div>' +
      '<div class="filter-foot"><label class="sort-control"><span>排序</span><select class="sort-select" id="plugin-sort" data-sort-tab="' + tab + '" aria-label="排序方式">' + sortOpts + '</select></label>' +
        '<button class="filter-clear" type="button" data-action="clear-filters"' + (active ? '' : ' hidden') + '>清除筛选</button></div>' +
      '</div></details></div>';
  }
  function sectionCountsFor(items, sectionOf) {
    const counts = {};
    for (const item of items) { const s = sectionOf(item); counts[s] = (counts[s] || 0) + 1; }
    return counts;
  }
  function installedViewData() {
    const d = store.data;
    const all = d.plugins || [];
    const updateIds = new Set(updateEntries().map(({ pkg }) => pkg.id));
    const quickTests = {
      all: () => true,
      errors: pluginHasErrors,
      disabled: pluginAllDisabled,
      panels: pluginHasPanels,
      updates: (p) => updateIds.has(p.id),
    };
    const quickDefs = [
      { key: 'all', label: '全部' },
      { key: 'errors', label: '需要处理' },
      { key: 'disabled', label: '已停用' },
      { key: 'panels', label: '有面板' },
      { key: 'updates', label: '可更新' },
    ];
    const { section, quick } = pluginFilterState('installed');
    const activeQuick = quickTests[quick] ? quick : 'all';
    const filtered = all.filter((p) => {
      if (section !== 'all' && pluginSection(p) !== section) return false;
      if (!quickTests[activeQuick](p)) return false;
      return !store.query.trim() || proMatchTerms(pluginSearchText(p) + ' ' + sectionLabel(pluginSection(p)), store.query);
    });
    const list = pluginListSort('installed', filtered);
    const sortMode = (store.sorts && store.sorts.installed) || 'default';
    const grouped = sortMode === 'default';
    const cardOf = (p) => workspace.featureCard(p, updateIds.has(p.id));
    let bodyHtml;
    if (!list.length) {
      bodyHtml = '<div class="empty"><strong>没有匹配的功能</strong>试试其他关键词，或清除筛选。<br>' + workspace.link('available','发现新功能') + '</div>';
    } else if (grouped) {
      const groups = {};
      for (const p of list) { const k = pluginSection(p); (groups[k] || (groups[k] = [])).push(p); }
      bodyHtml = '<div class="feature-groups">' + SECTION_ORDER.filter((k) => groups[k]).map((k, i) =>
        '<section class="feature-group" data-section="' + esc(k) + '" style="--gi:' + i + '" aria-label="' + esc(sectionLabel(k)) + '">' +
        '<header class="feature-group-head"><span class="group-glyph tone-' + k + '">' + workspace.svg(SECTION_ICON[k] || 'grid') + '</span>' +
        '<h3>' + esc(sectionLabel(k)) + '</h3>' +
        '<span class="group-desc">' + esc(sectionDesc(k)) + '</span></header>' +
        '<div class="feature-grid">' + groups[k].map(cardOf).join('') + '</div></section>').join('') + '</div>';
    } else {
      bodyHtml = '<div class="feature-grid feature-grid-flat">' + list.map(cardOf).join('') + '</div>';
    }
    const disabled = all.filter(pluginAllDisabled).length;
    const need = all.filter(pluginHasErrors).length;
    const stats = [all.length + ' 个功能', (all.length - disabled) + ' 个已启用'];
    if (disabled) stats.push(disabled + ' 个已停用');
    if (need) stats.push(need + ' 个需设置');
    return { all, updateIds, quickDefs, section, quick, activeQuick, list, idSet: new Set(list.map((p) => p.id)), sortMode, grouped, bodyHtml, stats, total: all.length, shown: list.length };
  }
  function renderInstalled() {
    const d = store.data;
    const all = d.plugins || [];
    if (!all.length) {
      return '<div class="page library-page"><div class="library-top"><header class="library-heading"><h2>我的功能</h2><p>还没有安装功能</p></header>' + workspace.tabs(true) + '</div><div class="empty"><strong>还没有安装功能</strong>' + workspace.link('available','选择第一个功能') + '</div></div>';
    }
    const v = installedViewData();
    const recent = recentPlugins().map((r) => ({ r, p: all.find((p) => p.id === r.id) })).filter((x) => x.p).slice(0, 4);
    const recentHtml = recent.length ? '<section class="recent-strip library-recent" aria-label="最近使用"><div class="recent-head"><span class="recent-label">最近使用</span><span class="recent-hint">点按继续</span></div><div class="recent-list">' +
      recent.map(({ r, p }) => {
        let attrs = 'data-action="open-plugin" data-id="' + esc(p.id) + '" data-field=""';
        let name = workspace.title(p);
        const panel = r.panel && (p.panels || []).find((x) => x.id === r.panel);
        if (panel) { attrs = 'data-action="open-panel" data-id="' + esc(p.id) + '" data-panel="' + esc(panel.id) + '"'; name = panel.title || name; }
        else if (p.id === 'oai' && (r.target || p.id === 'oai')) { attrs = 'data-action="jump" data-to="oai" data-part=""'; name = 'AI 供应商与房间'; }
        else if (p.id === 'ambient' && (r.target || p.id === 'ambient')) { attrs = 'data-action="jump" data-to="ambient" data-part=""'; name = '角色与记录'; }
        else if (r.target) { attrs = 'data-action="jump" data-to="' + esc(p.id) + '" data-part=""'; }
        return '<button type="button" class="recent-chip" ' + attrs + ' title="' + esc(name + ' · ' + recentTimeLabel(r.at)) + '"><span class="recent-dot tone-' + pluginSection(p) + '">' +
          workspace.svg(workspace.iconOf(p)) + '</span><span class="recent-name">' + esc(name) + '</span></button>';
      }).join('') + '</div></section>' : '';
    return '<div class="page library-page installed-page ' + (v.grouped ? 'grouped' : 'flat') + '">' +
      '<div class="library-top"><header class="library-heading"><h2>我的功能</h2><p>' + esc(v.stats.join(' · ')) + '</p></header>' + workspace.tabs(true) + '</div>' +
      filterBarHtml('installed', v.total, sectionCountsFor(all, pluginSection), v.quickDefs, v.shown,
        [['default', '按用途分组'], ['name', '按名称'], ['status', '问题优先'], ['recent', '最近使用']]) +
      recentHtml + '<div class="library-results" data-library-results="installed" data-complete="' + (!store.query.trim() && v.section === 'all' && v.quick === 'all' && v.list.length === all.length ? '1' : '0') + '" data-view="' + esc('installed:' + (v.grouped ? 'grouped' : 'flat') + ':' + v.sortMode) + '">' + v.bodyHtml + '</div></div>';
  }
  function installedForEntry(entry) {
    const d = store.data;
    return d.plugins.find((p) => p.id === entry.id || (p.features || []).some((f) => f.id === entry.id));
  }
  function catalogDetailHtml(entry) {
    const pkg = installedForEntry(entry);
    const installed = !!pkg;
    const canUpdate = installed && newerEntry(entry, pkg);
    const pinned = !!(pkg && pkg.pinned);
    const disabled = !!(pkg && pluginAllDisabled(pkg));
    const panels = (pkg && pkg.panels) || [];
    const hasSchema = !!(pkg && (pkg.config_schema || []).length);
    const prevs = (pkg && pkg.previous_versions) || [];
    const featureId = pkg && (pkg.features || []).length ? pkg.features[0].id : entry.id;
    const name = entry.display_name || entry.id;
    let statusChip = '', statusText = '', statusTone = '';
    if (!installed) {
      statusChip = '未安装'; statusText = '还没有安装。安装完成后可以在「已安装」里启用、配置或打开面板。';
    } else if (disabled) {
      statusChip = '已安装但已停用'; statusTone = 'warn'; statusText = '已安装 v' + pkg.version + '，当前处于停用状态；重新启用后即可使用，已有配置会保留。';
    } else if (pinned) {
      statusChip = '已锁版'; statusTone = 'warn'; statusText = '当前版本 v' + pkg.version + ' 已锁定，自动更新会跳过它' + (canUpdate ? '（已有新版本 v' + entry.version + ' 可更新）' : '') + '。解除锁版后才能自动更新。';
    } else if (canUpdate) {
      statusChip = '有新版本 v' + entry.version; statusTone = 'warn'; statusText = '当前已安装 v' + pkg.version + '，可以更新到 v' + entry.version + '；更新会保留现有配置与数据。';
    } else {
      statusChip = '已安装 v' + pkg.version + ' · 最新'; statusTone = 'ok';
      statusText = '已经安装并且是最新版本，不需要重复安装。' + (panels.length ? '可以直接打开面板继续使用。' : hasSchema ? '可以打开配置调整它的行为。' : '');
    }
    const btn = (action, attrs, label, cls) => '<button type="button" class="tonal-btn ' + (cls || 'outline') + '" data-action="' + action + '"' + attrs + '>' + label + '</button>';
    let primary = '';
    if (!installed) primary = btn('install-from-repo', ' data-id="' + esc(entry.id) + '"', '安装此功能', 'primary');
    else if (disabled) primary = btn('enable-plugin', ' data-id="' + esc(featureId) + '" data-plugin="' + esc(pkg.id) + '"', '重新启用', 'primary');
    else if (pinned) primary = btn('lock-plugin', ' data-id="' + esc(pkg.id) + '" data-pinned="0"', '解除锁版', 'primary');
    else if (canUpdate) primary = btn('install-from-repo', ' data-id="' + esc(entry.id) + '"', '更新到 v' + esc(entry.version), 'primary');
    else if (pkg.id === 'ambient') primary = btn('go-ambient', '', '打开角色与记录', 'primary');
    else if (pkg.id === 'oai') primary = btn('go-oai', '', '打开 AI 供应商', 'primary');
    else if (panels.length) primary = btn('open-panel', ' data-id="' + esc(pkg.id) + '" data-panel="' + esc(panels[0].id) + '"', '打开' + esc(panels[0].title || '面板'), 'primary');
    else if (hasSchema) primary = btn('open-plugin-config', ' data-id="' + esc(pkg.id) + '"', '打开配置', 'primary');
    else if (prevs.length) primary = btn('rollback-plugin', ' data-id="' + esc(pkg.id) + '"', '回退到 v' + esc(prevs[prevs.length - 1]), 'primary');
    else primary = btn('open-plugin', ' data-id="' + esc(pkg.id) + '"', '管理此功能', 'primary');
    const secondary = [];
    if (installed) {
      if (canUpdate && pinned) secondary.push(btn('install-from-repo', ' data-id="' + esc(entry.id) + '"', '仍要更新到 v' + esc(entry.version)));
      if (hasSchema && !pluginConfigPanel(pkg) && primary.indexOf('data-action="open-plugin-config"') < 0) secondary.push(btn('open-plugin-config', ' data-id="' + esc(pkg.id) + '"', '打开配置'));
      if (panels.length && primary.indexOf('data-panel=') < 0) secondary.push(btn('open-panel', ' data-id="' + esc(pkg.id) + '" data-panel="' + esc(panels[0].id) + '"', panels.length > 1 ? '打开面板（' + panels.length + '）' : '打开面板'));
      if (prevs.length) secondary.push(btn('rollback-plugin', ' data-id="' + esc(pkg.id) + '"', '回退到 v' + esc(prevs[prevs.length - 1])));
      if (primary.indexOf('data-action="open-plugin"') < 0) secondary.push(btn('open-plugin', ' data-id="' + esc(pkg.id) + '"', '管理详情'));
    }
    const perms = entry.permissions || (pkg && pkg.permissions) || [];
    const permPlain = perms.length
      ? '<div class="perm-block"><div class="perm-title">安装后它会使用这些能力</div><div class="perm-list">' + perms.map((p) => '<span class="perm-item">' + esc(permHuman(p)) + '</span>').join('') + '</div></div>'
      : '';
    const lookupName = (id) => { const x = installedForEntry({ id }) || (store.data.catalog || []).find((c) => c.id === id); return (x && (x.display_name || x.id)) || id; };
    const deps = (entry.requires || []).length
      ? '<div class="perm-block"><div class="perm-title">还需要这些功能配合</div><ul class="list-plain">' + entry.requires.map((r) => '<li><b>' + esc(lookupName(r.id)) + '</b> ' + (r.optional ? '可选 · 缺少时会降级' : '必需') + '</li>').join('') + '</ul></div>'
      : '';
    const features = (entry.features || []).length > 1
      ? '<p class="card-sub">包含 ' + entry.features.length + ' 个功能，共享同一进程：' + esc(entry.features.map(lookupName).join('、')) + '</p>' : '';
    const rawTech = '<details class="adv-details detail-advanced"><summary>高级信息与权限原文</summary><div class="adv-body">' +
      '<div class="card-meta">' + perms.map((p) => '<span class="chip outline">' + esc(p) + '</span>').join('') + '<span class="chip">包 ' + esc(entry.id) + '</span><span class="chip">仓库 v' + esc(entry.version) + '</span><span class="chip">' + fmtSize(entry.size) + '</span></div>' +
      (installed ? '<div class="card-meta"><span class="chip outline">已安装 v' + esc(pkg.version) + '</span><span class="chip outline">来源 ' + esc(pkg.source || '—') + '</span>' + (pinned ? '<span class="chip warn">已锁版</span>' : '') + (prevs.length ? '<span class="chip">可回退 ' + esc(prevs.length) + ' 个版本</span>' : '') + '</div>' : '') +
      (installed && (pkg.commands || []).length ? '<div class="section-head"><h2>常用指令</h2></div><ul class="list-plain">' + pkg.commands.slice(0, 6).map((c) => '<li><code>' + esc(((store.data.host && store.data.host.prefixes) || ['/'])[0] + c.name) + (c.args ? ' ' + esc(c.args) : '') + '</code> ' + esc(c.note || '') + '</li>').join('') + '</ul>' : '') +
      (installed ? '<div class="card-actions"><button type="button" class="mini-btn" data-action="lock-plugin" data-id="' + esc(pkg.id) + '" data-pinned="' + (pinned ? '0' : '1') + '">' + (pinned ? '解除锁版' : '锁定版本（跳过自动更新）') + '</button>' + ((prevs || []).length ? '<button type="button" class="mini-btn" data-action="rollback-plugin" data-id="' + esc(pkg.id) + '">回退版本</button>' : '') + '<button type="button" class="mini-btn danger" data-action="remove-plugin" data-id="' + esc(pkg.id) + '">卸载</button></div>' : '') +
      '</div></details>';
    return '<div class="catalog-detail">' +
      '<div class="detail-status ' + statusTone + '"><span class="chip ' + (statusTone || 'on') + '">' + esc(statusChip) + '</span><p>' + esc(statusText) + '</p></div>' +
      '<p class="card-sub detail-summary">' + esc(entry.summary || entry.tagline || '') + '</p>' +
      '<div class="detail-actions catalog-actions">' + primary + secondary.join('') + '</div>' +
      features + permPlain + deps + rawTech + '</div>';
  }

  function availableViewData() {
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
      { key: 'all', label: '全部' },
      { key: 'not_installed', label: '未安装' },
      { key: 'updates', label: '可更新' },
      { key: 'panels', label: '有面板' },
    ];
    const { section, quick } = pluginFilterState('available');
    const activeQuick = quickTests[quick] ? quick : 'all';
    const filtered = rowsData.filter((r) => {
      const e = r.e;
      if (section !== 'all' && catalogSection(e) !== section) return false;
      if (!quickTests[activeQuick](r)) return false;
      return !store.query.trim() || proMatchTerms([e.id, e.display_name, e.summary, e.tagline, (e.features || []).join(' '), sectionLabel(catalogSection(e))].join(' '), store.query);
    });
    const sortMode = (store.sorts && store.sorts.available) || 'default';
    const sorted = pluginListSort('available', filtered.map((r) => Object.assign({}, r.e, { _row: r }))).map((x) => x._row);
    const rowHtml = workspace.catalogRow;
    let listHtml = '';
    if (!sorted.length) {
      if (all.length && activeQuick === 'not_installed' && rowsData.every((r) => r.installed)) {
        listHtml = '<div class="empty"><strong>目录里的功能都已安装</strong>当前没有需要安装的项目；有可更新版本时会在「更新」页提醒。</div>';
      } else {
        listHtml = '<div class="empty"><strong>没有匹配的功能</strong>调整筛选条件，或清除筛选查看全部 ' + all.length + ' 项。</div>';
      }
    } else if (sortMode === 'default') {
      const grouped = {};
      for (const r of sorted) { const k = catalogSection(r.e); (grouped[k] = grouped[k] || []).push(r); }
      listHtml = '<div class="feature-groups available-groups">' + SECTION_ORDER.filter((k) => grouped[k] && grouped[k].length).map((k, i) =>
        '<section class="avail-group feature-group" data-section="' + esc(k) + '" style="--gi:' + i + '" aria-label="' + esc(sectionLabel(k)) + '"><div class="avail-group-head"><span class="group-glyph tone-' + k + '">' + workspace.svg(SECTION_ICON[k] || 'grid') + '</span><h3>' + esc(sectionLabel(k)) + '</h3></div>' +
        '<p class="avail-group-desc">' + esc(sectionDesc(k)) + '</p>' +
        '<div class="avail-grid">' + grouped[k].map(rowHtml).join('') + '</div></section>').join('') + '</div>';
    } else {
      listHtml = '<div class="avail-grid avail-grid-flat">' + sorted.map(rowHtml).join('') + '</div>';
    }
    const noFilter = !store.query.trim() && section === 'all' && activeQuick === 'all' && sortMode === 'default';
    const suggestions = sorted.filter((r) => !r.installed).slice(0, 3);
    const rec = noFilter && suggestions.length
      ? '<div class="recommend-card"><div class="avail-group-head"><span class="group-glyph tone-ai">' + workspace.svg('sparkle') + '</span><h3>还没安装</h3></div><div class="avail-grid">' + suggestions.map(rowHtml).join('') + '</div></div>' : '';
    const installedInCatalog = rowsData.filter((r) => r.installed).length;
    const missing = all.length - installedInCatalog;
    const upgradable = rowsData.filter((r) => r.canUpdate).length;
    const avStats = [all.length + ' 个功能', installedInCatalog + ' 个已安装'];
    if (missing > 0) avStats.push(missing + ' 个可安装'); else avStats.push('全部已安装');
    if (upgradable > 0) avStats.push(upgradable + ' 个可更新');
    return { all, rowsData, quickDefs, section, quick, activeQuick, sorted, idSet: new Set(sorted.map((r) => r.e.id)), sortMode, listHtml, rec, avStats, total: all.length, shown: sorted.length };
  }
  function renderAvailable() {
    const d = store.data;
    const all = d.catalog || [];
    const v = availableViewData();
    if (!all.length) {
      return '<div class="page library-page available-page grouped"><div class="library-top"><header class="library-heading"><h2>发现新功能</h2><p>更新目录为空</p></header>' + workspace.tabs(false) + '</div><div class="library-results" data-library-results="available"><div class="empty"><strong>更新目录为空</strong>检查更新后，就可以在这里安装新功能。<br>' + workspace.link('updates','前往更新') + '</div></div></div>';
    }
    return '<div class="page library-page available-page ' + (v.sortMode === 'default' ? 'grouped' : 'flat') + '">' +
      '<div class="library-top"><header class="library-heading"><h2>发现新功能</h2><p>' + esc(v.avStats.join(' · ')) + '</p></header>' + workspace.tabs(false) + '</div>' +
      filterBarHtml('available', v.total, sectionCountsFor(all, catalogSection), v.quickDefs, v.shown,
        [['default', '按用途分组'], ['name', '按名称'], ['size', '按体积']]) +
      '<div class="library-results" data-library-results="available" data-complete="' + (!store.query.trim() && v.section === 'all' && v.quick === 'all' && v.sorted.length === all.length ? '1' : '0') + '" data-view="' + esc('available:' + (v.sortMode === 'default' ? 'grouped' : 'flat') + ':' + v.sortMode) + '">' + v.rec + v.listHtml + '</div></div>';
  }
  function updateLibraryFilterDom(curPage, tab, v, sortOptions) {
    const curFilter = curPage.querySelector('.filter-panel');
    if (!curFilter) return;
    curFilter.querySelectorAll('.filter-chip').forEach((b) => {
      const on = (b.dataset.section || 'all') === v.section;
      b.classList.toggle('active', on); b.setAttribute('aria-pressed', String(on));
    });
    curFilter.querySelectorAll('.quick-chip').forEach((b) => {
      const on = (b.dataset.quick || 'all') === v.quick;
      b.classList.toggle('active', on); b.setAttribute('aria-pressed', String(on));
    });
    const selected = [];
    if (v.section !== 'all') selected.push(sectionLabel(v.section));
    if (v.quick !== 'all') { const d = v.quickDefs.find((x) => x.key === v.quick); if (d) selected.push(d.label); }
    const q = String(store.query || '').trim();
    const active = v.section !== 'all' || v.quick !== 'all' || !!q;
    const sortLabel = (sortOptions.find(([value]) => value === v.sortMode) || [null, ''])[1];
    const selectedWithSort = selected.concat(v.sortMode !== 'default' && sortLabel ? [sortLabel] : []);
    const summary = curFilter.querySelector('.filter-label small');
    if (summary) {
      const hint = selectedWithSort.length ? selectedWithSort.join(' · ') : (q ? '搜索 “' + q + '”' : '全部用途 · 全部状态 · ' + (sortLabel || '默认排序'));
      if (summary.textContent !== hint) summary.textContent = hint;
    }
    const badge = curFilter.querySelector('.filter-total-badge');
    if (badge) {
      const text = v.shown + ' 项';
      if (badge.textContent !== text) badge.textContent = text;
    }
    const clear = curFilter.querySelector('.filter-clear');
    if (clear) clear.hidden = !active;
    const sort = curFilter.querySelector('#plugin-sort');
    if (sort) {
      const opts = sortOptions.map(([value, label]) => '<option value="' + esc(value) + '">' + esc(label) + '</option>').join('');
      if (sort.dataset.opts !== opts) { sort.innerHTML = opts; sort.dataset.opts = opts; }
      if (sort.value !== v.sortMode) sort.value = v.sortMode;
    }
  }
  function updateLibraryView() {
    if (!store.data || !['installed', 'available'].includes(store.tab)) { render(true); return false; }
    const curPage = document.querySelector('#content .page');
    if (!curPage) { render(true); return false; }
    const tab = store.tab;
    let view, resultsHtml, pageClass, statsText, sortOptions, shape;
    if (tab === 'installed') {
      view = installedViewData();
      resultsHtml = view.bodyHtml;
      shape = view.grouped ? 'grouped' : 'flat';
      pageClass = 'page library-page installed-page ' + shape;
      statsText = view.stats.join(' · ');
      sortOptions = [['default', '按用途分组'], ['name', '按名称'], ['status', '问题优先'], ['recent', '最近使用']];
    } else {
      if (!(store.data.catalog || []).length) { render(true); return false; }
      view = availableViewData();
      resultsHtml = view.rec + view.listHtml;
      shape = view.sortMode === 'default' ? 'grouped' : 'flat';
      pageClass = 'page library-page available-page ' + shape;
      statsText = view.avStats.join(' · ');
      sortOptions = [['default', '按用途分组'], ['name', '按名称'], ['size', '按体积']];
    }
    const results = curPage.querySelector('[data-library-results]');
    if (!results) { render(true); return false; }
    const viewKey = tab + ':' + shape + ':' + view.sortMode;
    const activeFilter = !!store.query.trim() || view.section !== 'all' || view.quick !== 'all';
    const visibleIds = view.idSet;
    const nonEmpty = view.shown > 0;
    const canFast = results.dataset.complete === '1' && results.dataset.view === viewKey && nonEmpty
      && results.querySelectorAll('.plugin-card[data-id], .avail-row[data-id]').length > 0;
    if (canFast) {
      // 快路径：只切换现有卡片显隐并更新分组计数，不重建任何节点，避免筛选闪烁
      results.querySelectorAll('.plugin-card[data-id], .avail-row[data-id]').forEach((card) => {
        const show = visibleIds.has(card.dataset.id);
        if (card.hidden === show) card.hidden = !show;
      });
      if (shape === 'grouped') {
        const counts = new Map();
        if (tab === 'installed') {
          for (const p of view.list) { const k = pluginSection(p); counts.set(k, (counts.get(k) || 0) + 1); }
        } else {
          for (const r of view.sorted) { const k = catalogSection(r.e); counts.set(k, (counts.get(k) || 0) + 1); }
        }
        results.querySelectorAll('.feature-group[data-section]').forEach((groupEl) => {
          const n = counts.get(groupEl.dataset.section) || 0;
          if (groupEl.hidden === (n > 0)) groupEl.hidden = n === 0;
        });
        const rec = results.querySelector('.recommend-card');
        if (rec) rec.hidden = activeFilter;
      }
    } else {
      if (results.dataset.view !== viewKey || !nonEmpty) {
        results.innerHTML = resultsHtml;
        results.dataset.complete = (!activeFilter && view.shown === view.total) ? '1' : '0';
        results.dataset.view = viewKey;
      } else {
        // 视图形状未变但全量节点缺失（如上次是过滤态渲染）：重建一次并标记完整
        results.innerHTML = resultsHtml;
        results.dataset.complete = (!activeFilter && view.shown === view.total) ? '1' : '0';
        results.dataset.view = viewKey;
      }
    }
    updateLibraryFilterDom(curPage, tab, view, sortOptions);
    if (curPage.className !== pageClass) curPage.className = pageClass;
    const heading = curPage.querySelector('.library-heading p');
    if (heading && heading.textContent !== statsText) heading.textContent = statsText;
    store.lastSig = contentSignature(); store.lastTab = store.tab; store.renderCount += 1;
    updateTopbarTitle();
    return true;
  }
  function renderUpdates() {
    const d = store.data;
    const u = d.update || {};
    const ur = d.update_remote || {};
    const us = d.update_status || {};
    const cu = d.core_update || {};
    const consoleVer = d.console_version || '—';
    const remoteConsole = (ur && ur.console && ur.console.version) || '';
    const remoteCore = (ur && ur.core && ur.core.version) || '';
    const consoleNewer = !!remoteConsole && verCmp(remoteConsole, consoleVer) > 0;
    const coreNewer = !!remoteCore && verCmp(remoteCore, d.host.version) > 0;
    const corePending = cu && cu.status === 'pending';
    const entries = updateEntries().filter(({ entry, pkg }) => matchesText(pluginSearchText(pkg) + ' ' + entry.summary, store.query));
    const list = entries.map(({ entry, pkg }) => {
      const epochJump = epochOf(entry) !== epochOf(pkg);
      const major = !epochJump && verParts(entry.version)[0] !== verParts(pkg.version)[0];
      const oldPerms = pkg.permissions || [];
      const added = (entry.permissions || []).filter((p) => !oldPerms.includes(p));
      const needsConfirm = epochJump || major || added.length > 0;
      return '<article class="card update-item"><div class="card-row">' + monogram(pkg.display_name, pkg.id) +
        '<div class="card-main"><h3 class="card-title">' + esc(pkg.display_name) + '<span class="chip outline">v' + esc(pkg.version) + '</span><span class="chip on">→ v' + esc(entry.version) + '</span>' + (pkg.pinned ? '<span class="chip warn">已锁版</span>' : '') + '</h3>' +
        '<p class="card-sub">' + esc(entry.summary || pkg.summary) + '</p>' +
        '<div class="card-meta">' + (needsConfirm ? '<span class="chip warn">需要你确认后再装</span>' : '<span class="chip ok">可以直接安全更新</span>') +
        (added.length ? '<span class="chip warn">新增能力：' + esc(added.map(permHuman).join('、')) + '</span>' : '<span class="chip">权限不变</span>') +
        (major ? '<span class="chip err">跨主版本，数据可能不兼容</span>' : '') + (epochJump ? '<span class="chip on">版本代次提升</span>' : '') +
        '<span class="chip">' + fmtSize(entry.size) + '</span></div>' +
        '<div class="card-actions"><button class="mini-btn primary" data-action="update-one" data-id="' + esc(pkg.id) + '" ' + (pkg.pinned ? 'disabled' : '') + '>更新到 v' + esc(entry.version) + '</button>' +
        '<button class="mini-btn" data-action="toggle-lock" data-id="' + esc(pkg.id) + '" data-pinned="' + (pkg.pinned ? '0' : '1') + '">' + (pkg.pinned ? '解除锁版' : '锁住当前版') + '</button></div>' +
        '</div></div></article>';
    }).join('');
    const autoToggle = '<label class="switch"><input type="checkbox" data-action="toggle-auto" ' + (u.auto ? 'checked' : '') + ' aria-label="自动更新"><span class="track"></span><span class="thumb"></span></label>';
    const lastCheck = us.last_check_at ? fmtWhen(us.last_check_at) : '尚未检查';
    const consoleStatus = consoleNewer
      ? '<span class="chip warn">可更新到 v' + esc(remoteConsole) + '</span><p class="card-sub">控制台页面会先校验签名，再热更新，不需要重启机器人，正在使用的页面会自动刷新资源。</p><div class="card-actions"><button class="mini-btn primary" data-action="update-console">更新控制台页面</button></div>'
      : '<span class="chip ok">已是最新</span><p class="card-sub">控制台页面（顶栏、按钮和图标）随版本单独更新，已签名校验后热生效。</p>' + (us.console && us.console.at ? '<p class="hint">上次更新：' + esc(fmtWhen(us.console.at)) + '</p>' : '');
    let coreStatus = '';
    if (corePending) {
      coreStatus = '<span class="chip warn">新版本 v' + esc(cu.to_version || '') + ' 已下载，等待重启</span><p class="card-sub">程序已替换并通过签名校验；重启后将自动做健康检查，若连续启动失败会自动回退。</p>' + (d.core_rollback_available ? '<div class="card-actions"><button class="mini-btn" data-action="update-core-rollback">回退到 v' + esc(cu.from_version || '上一版') + '</button></div>' : '');
    } else if (coreNewer) {
      coreStatus = '<span class="chip warn">可更新到 v' + esc(remoteCore) + '</span><p class="card-sub">会整包下载并校验签名与哈希，确认无误后原子替换程序并安全重启；旧版本保留，可一键回退。</p>' + (ur && ur.core && ur.core.notes ? '<p class="hint">更新说明：' + esc(ur.core.notes) + '</p>' : '') + '<div class="card-actions"><button class="mini-btn primary" data-action="update-core">下载并安全重启</button></div>';
    } else {
      coreStatus = '<span class="chip ok">已是最新</span><p class="card-sub">宿主核心更新会整包验签、原子替换并保留回滚；新版本通过健康检查后自动确认。</p>' + (us.core && us.core.status === 'healthy' ? '<p class="hint">v' + esc(us.core.version || '') + ' 健康检查通过</p>' : us.core && us.core.status === 'rolled_back' ? '<p class="hint">上次自动回退：' + esc(us.core.error || '') + '</p>' : '');
    }
    const consoleCard = '<article class="card update-asset-card"><div class="card-main"><h3 class="card-title">控制台页面<span class="chip outline">v' + esc(consoleVer) + '</span></h3>' + consoleStatus + '</div></article>';
    const coreCard = '<article class="card update-asset-card"><div class="card-main"><h3 class="card-title">宿主核心<span class="chip outline">v' + esc(d.host.version) + '</span></h3>' + coreStatus + (d.core_rollback_available && !corePending ? '<div class="card-actions"><button class="mini-btn" data-action="update-core-rollback">回退到上一版本</button></div>' : '') + '</div></article>';
    const repoText = (u.repositories && u.repositories.length) ? u.repositories.join(' · ') : '未配置（可在系统设置或 CLI 配置）';
    return '<div class="page"><div class="hero-card update-hero"><div class="hero-head"><div><h2>更新与版本</h2><p class="card-sub">更新前都会校验签名；已装版本在失败时保持不变，可放心检查。</p></div><span class="chip outline">当前 v' + esc(d.host.version) + '</span></div>' +
      '<div class="update-status-row"><span class="chip ' + (u.auto ? 'ok' : 'outline') + '">自动更新' + (u.auto ? '已开启' : '已关闭') + '</span><span class="chip">上次检查 ' + esc(lastCheck) + '</span><span class="chip">维护窗口 ' + esc((u.window_start || '') + '–' + (u.window_end || '')) + '</span></div>' +
      '<div class="detail-actions" style="margin-bottom:0"><button class="tonal-btn primary" data-action="update-check">检查更新</button><button class="tonal-btn outline" data-action="update-all">一键应用可用更新</button></div></div>' +
      '<div class="card"><div class="switch-row"><div><div class="label">自动更新</div><div class="hint">默认开启：新版本发布后在维护窗口内自动更新插件、控制台页面和宿主核心；已锁版的插件会跳过，需要新增权限或跨主版本的更新会停下来等你确认。</div></div>' + autoToggle + '</div></div>' +
      '<div class="section-head"><h2>页面与核心</h2><span>控制台页面热更新 · 核心安全重启</span></div>' + consoleCard + coreCard +
      '<div class="section-head"><h2>可用更新</h2><span>' + entries.length + ' 项</span></div>' +
      (list || '<div class="empty"><strong>暂无可用更新</strong>点击「检查更新」拉取最新签名更新信息。</div>') +
      '<details class="adv-details"><summary>高级更新信息（更新源、通道与维护计划）</summary><div class="adv-body"><div class="info-grid">' +
      '<div class="info-tile"><b>更新源</b><span>' + esc(repoText) + '</span></div>' +
      '<div class="info-tile"><b>通道</b><span>' + esc(u.channel || 'stable') + '</span></div>' +
      '<div class="info-tile"><b>维护窗口</b><span>' + esc((u.window_start || '') + ' – ' + (u.window_end || '')) + '</span></div>' +
      '<div class="info-tile"><b>检查间隔</b><span>' + esc((u.check_interval_minutes || 360) + ' 分钟 · 抖动 ' + (u.jitter_seconds || 0) + ' 秒') + '</span></div>' +
      '<div class="info-tile"><b>远程控制台版本</b><span>' + esc(remoteConsole || '未发现') + '</span></div>' +
      '<div class="info-tile"><b>远程核心版本</b><span>' + esc(remoteCore || '未发现') + '</span></div></div>' +
      ((ur.console_error || ur.core_error) ? '<p class="hint">读取远程更新信息时遇到问题：' + esc(ur.console_error || ur.core_error) + '</p>' : '') +
      '<div class="card-actions"><button class="mini-btn" data-action="go-settings">修改更新设置</button></div></div></details></div>';
  }

  async function loadRecoveryData() {
    const seq = ++store.recoverySeq;
    try {
      const [r, f, u, t] = await Promise.all([
        api('/api/receipts?status=unresolved&limit=100').catch((e) => ({ __error: e.message || String(e) })),
        api('/api/receipts?status=failed&limit=100&include_dismissed=1').catch((e) => ({ __error: e.message || String(e) })),
        api('/api/receipts?status=unverified&limit=30').catch(() => ({ receipts: [] })),
        api('/api/tasks').catch((e) => ({ __error: e.message || String(e) })),
      ]);
      if (seq !== store.recoverySeq) return;
      if (r && r.__error) { store.receiptsError = r.__error; } else { store.receipts = (r && r.receipts) || []; store.receiptsError = ''; }
      if (f && f.__error) { store.failedError = f.__error; } else { const all = (f && f.receipts) || []; store.failedReceipts = all.filter((r) => !(Number(r.dismissed_at || 0) > 0)); store.failedDismissed = all.filter((r) => Number(r.dismissed_at || 0) > 0); store.failedError = ''; }
      store.unverifiedReceipts = (u && u.receipts) || [];
      if (t && t.__error) { store.tasksError = t.__error; } else { store.tasks = (t && t.tasks) || []; store.tasksError = ''; }
      store.recoveryLoadedAt = Date.now();
      store.dataRev += 1;
    } catch (e) {
      store.receiptsError = e.message || String(e);
      store.failedError = e.message || String(e);
      store.tasksError = e.message || String(e);
    }
  }
  function featureDisplayName(feature) {
    const id = String(feature || '').trim();
    const pkg = id ? ((store.data && store.data.plugins) || []).find((p) => p.id === id || (p.features || []).some((f) => f.id === id)) : null;
    if (pkg && pkg.display_name) return pkg.display_name;
    return id ? '功能 ' + id : '消息发送';
  }
  function platformName(p) {
    const s = String(p || '').toLowerCase();
    if (s === 'red' || s === 'qq') return 'QQ';
    if (s === 'wechat' || s === 'wx') return '微信';
    return p ? String(p) : '平台';
  }
  function receiptTarget(r) {
    const plat = platformName(r.platform);
    const raw = String(r.group_id || r.channel_id || '').trim();
    if (!raw) return plat;
    if (raw.startsWith('private:')) return plat + ' 私聊 ' + raw.slice(8);
    if (raw.endsWith('@chatroom')) return plat + ' 群 ' + raw.replace(/@chatroom$/, '');
    if (r.group_id) return plat + ' 群 ' + raw;
    if (/^\d+$/.test(raw)) return plat + ' 会话 ' + raw;
    return plat + ' ' + raw;
  }
  function receiptStatusLabel(st) {
    return ({ sent: '已确认送达', failed: '未送达', pending: '核对中', unknown: '核对中', unverified: '已停止自动核对' })[st] || '核对中';
  }
  function receiptPreviewText(r) {
    const raw = String(r && r.text || '').trim();
    if (!raw) return '';
    let clean;
    if (raw.startsWith('__file__:')) {
      const name = raw.slice(9).trim();
      const kind = String(r && r.media_kind || '').toLowerCase();
      const label = kind === 'img' ? '图片' : kind === 'video' ? '视频' : kind === 'audio' ? '语音' : '文件';
      clean = '[' + label + '] ' + name;
    } else if (raw.includes('<')) {
      let xml = raw
        .replace(/<(?:satori-qq:)?mface\b[^>]*?\bsummary="([^"]*)"[^>]*\/?>/gi, (_, summary) => summary || '[表情]')
        .replace(/<(?:satori-qq:)?mface\b[^>]*\/?>/gi, '[表情]')
        .replace(/<(?:emoji|face)\b[^>]*\/?>/gi, '[表情]')
        .replace(/<img\b[^>]*>/gi, (tag) => /sub[-_]type\s*=\s*["']?1/i.test(tag) ? '[动画表情]' : '[图片]')
        .replace(/<image\b[^>]*>/gi, '[图片]')
        .replace(/<video\b[^>]*>(?:[\s\S]*?<\/video>)?/gi, '[视频]')
        .replace(/<(?:audio|record)\b[^>]*>(?:[\s\S]*?<\/(?:audio|record)>)?/gi, '[语音]')
        .replace(/<file\b[^>]*?\b(?:name|title)="([^"]*)"[^>]*\/?>/gi, (_, name) => name ? '[文件] ' + name : '[文件]')
        .replace(/<file\b[^>]*\/?>/gi, '[文件]')
        .replace(/<at\b[^>]*\btype="all"[^>]*\/?>/gi, '@全体成员')
        .replace(/<at\b[^>]*\bname="([^"]*)"[^>]*\/?>/gi, (_, name) => name ? '@' + name : '@某人')
        .replace(/<at\b[^>]*\/?>/gi, '@某人')
        .replace(/<(?:json|lightapp|ark|xml)\b[^>]*>(?:[\s\S]*?<\/(?:json|lightapp|ark|xml)>)?/gi, '[卡片消息]')
        .replace(/<message\b[^>]*\bforward\b[^>]*>/gi, '[合并转发] ')
        .replace(/<[^>]+>/g, '');
      xml = xml
        .replace(/&quot;/g, '"').replace(/&#39;|&apos;/g, "'")
        .replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&')
        .replace(/[ \t]+/g, ' ').replace(/\n{3,}/g, '\n\n').trim();
      clean = xml || raw.replace(/<[^>]+>/g, '').trim();
    } else {
      clean = raw;
    }
    return clean.length > 260 ? clean.slice(0, 260) + '…' : clean;
  }
  function receiptReason(r) {
    const d = String(r.detail || '');
    if (/session_stabilizing|kernel_offline/i.test(d)) return { key: 'stabilizing', label: '连接短暂不稳定', tone: 'warn', recheck: true, human: '发送时 QQ 连接正在稳定中或内核暂不可用，请求在交给 QQ 前被临时拒绝（503），消息没有送达。', advice: '新版本会由宿主自动等待并重试；仍看到这条说明自动重试已停止，不需要补发的话直接忽略即可。' };
    if (/media_unresolved|remote URLs cannot be fetched/i.test(d)) return { key: 'media', label: '媒体文件未上传', tone: 'err', recheck: false, human: '微信侧没有拿到要发送的图片或文件：平台只接受先上传的媒体，直接给远程链接会被拒绝，消息没有送达。', advice: '检查对应插件是否先上传本地文件；这条可以忽略。' };
    if (/send failed \(code=-13100\)|code=-13100|mface requires|mface element|no sendable elements|invalid element/i.test(d)) return { key: 'mface', label: '内容元素被平台拒绝', tone: 'err', recheck: false, human: '发送内容里有平台不支持的元素或表情参数无效（QQ 内核明确拒收），消息确定没有送达。', advice: '新版复读机已会补齐完整表情参数并在参数缺失时降级为文字；这条旧记录可直接忽略，不需要核对。' };
    if (/send failed \(code=120\)|code=120\b/.test(d)) return { key: 'code120', label: '平台拒绝该消息', tone: 'err', recheck: false, human: 'QQ 平台明确拒绝了这次发送（常见于内容审核、引用对象或发送频率限制，不是机器人掉线），消息确定没有送达。', advice: '新版网页截图已支持去掉引用重试并在失败时发文字链接兜底；旧记录可直接忽略。' };
    if (/send failed \(code=110\)|not_in_group|被移出|不在群/i.test(d)) return { key: 'notingroup', label: '账号不在群内或无发言权限', tone: 'err', recheck: false, human: '发送时机器人账号已不在目标群或被禁言/限制发言，平台明确拒收，消息没有送达。', advice: '检查机器人是否仍在群里、是否被禁言；不需要的旧记录点忽略即可。' };
    if (/send_rejected|invalid_request|HTTP 4\d\d.*(?:mface|emoji|no sendable|void|bad_request)/i.test(d)) return { key: 'rejected', label: '内容被平台拒绝', tone: 'err', recheck: false, human: '平台明确拒收了这次发送（内容、参数或权限不合规），消息确定没有送达。', advice: '查看技术详情里的具体原因，修正后再试；旧记录可直接忽略。' };
    if (/internal resource login not found/i.test(d)) return { key: 'foreignmedia', label: '媒体句柄属于其他账号或平台', tone: 'warn', recheck: false, human: '发送时引用的图片或文件句柄不属于本次发送的账号或平台（常见于把微信收到的媒体句柄原样发到 QQ，或反过来的跨平台转存），目标平台无法读取它，消息里的媒体没有送达。', advice: '新版防撤回会按目标账号重新上传媒体再发送；旧记录可直接忽略，若已收到文字兜底则无需处理。' };
    if (/resource unavailable|unregistered|media_expired|media_not_found|media not found|media link expired|no download context/i.test(d)) return { key: 'stale', label: '媒体资源已失效', tone: 'warn', recheck: false, human: '发送时引用的图片或文件句柄已过期或被清理（QQ 重启或临时文件回收后旧句柄会 404），平台没有收到有效媒体。', advice: '新版已改为发送前新鲜上传并使用持久资源索引；旧记录可直接忽略，若已收到文字兜底则无需处理。' };
    if (/HTTP 429|rate_limit|outbound_queue|busy/i.test(d)) return { key: 'throttled', label: '平台限流或队列繁忙', tone: 'warn', recheck: true, human: '发送前触发了限流或队列繁忙（429/503），请求还没交给 QQ，消息没有送达。', advice: '新版本宿主会自动等待并重试，多次仍失败才会显示在这里；旧记录可忽略。' };
    if (/no live connection/i.test(d)) return { key: 'offline', label: '账号当时不在线', tone: 'warn', recheck: true, human: '发送时对应账号的连接不在线，消息没有发出去。', advice: '确认账号恢复在线后，如仍需要请让对应功能重新发起；不需要则忽略。' };
    if (/send outcome unknown|code=-2|send_unknown/i.test(d)) return { key: 'unconfirmed', label: '结果未确认', tone: 'warn', recheck: true, human: '发送时没有拿到 QQ 的明确回执（可能仍在处理或确认超时），消息有可能已经送达，系统只查询记录核对，不会重复发送。', advice: '点「再核对一次」重新查询（只查不发）；确认不需要就点「忽略」收起。' };
    if (/not observed yet|reconcile retry|reconcile unconfirmed/i.test(d)) return { key: 'unconfirmed', label: '历史未确认记录', tone: 'warn', recheck: true, human: '这条记录此前结果不明且自动核对期内未找到对应消息；旧版本曾把「没查到」直接当成「未送达」，它也有可能实际已经发出。', advice: '点「再核对一次」重新查询（只查不发）；不需要处理就点「忽略」收起。' };
    if (/HTTP 4\d\d/i.test(d)) return { key: 'rejected', label: '被平台拒绝', tone: 'err', recheck: false, human: '平台以 4xx 拒绝了这次发送（格式、权限或内容不合规），消息确定没有送达。', advice: '展开技术详情查看原因，修正后再试；不需要的旧记录可忽略。' };
    if (/HTTP 5\d\d/i.test(d)) return { key: 'server', label: '平台服务异常', tone: 'err', recheck: true, human: '平台网关返回了 5xx 异常，本次请求没有拿到明确送达凭据。', advice: '可再核对一次确认平台状态，或直接忽略这条旧记录。' };
    return { key: 'other', label: '发送失败', tone: 'err', recheck: true, human: '这次发送平台明确返回了失败，没有确认到送达。', advice: '可再核对一次确认是否已有回执，或直接忽略这条记录。' };
  }
  function receiptDiagnostic(r) {
    const reason = receiptReason(r);
    let detail = String(r.detail || '—');
    for (const value of [r.text, r.group_id, r.channel_id, r.self_id, r.user_id]) {
      const raw = String(value || '').trim();
      if (raw) detail = detail.replaceAll(raw, '[已隐藏]');
    }
    detail = detail
      .replace(/https?:\/\/[^\s"'<>]+/gi, '[链接已隐藏]')
      .replace(/((?:authorization|cookie|token|password|secret|api[_-]?key)["']?\s*[:=]\s*).*/gi, '$1[已隐藏]')
      .replace(/\bBearer\s+\S+/gi, 'Bearer [已隐藏]');
    return [
      'Acumen · 发送失败 · ' + reason.label,
      fmtWhen(r.created_at) + ' · ' + platformName(r.platform) + ' · ' + featureDisplayName(r.feature),
      '回执：' + r.receipt_id + ' · 已核对 ' + (r.reconcile_attempts || 0) + ' 次',
      reason.human, '建议：' + reason.advice, '技术详情：', detail
    ].join('\n');
  }
  function receiptCard(r, failedMode, dismissedMode = false) {
    const id = r.receipt_id || '';
    const ids = (r.message_ids || []).join('、');
    const feat = featureDisplayName(r.feature);
    const target = receiptTarget(r);
    const preview = receiptPreviewText(r);
    const techKey = 'receipt-tech:' + id;
    const tech = '<details class="receipt-tech"' + dkeyAttr(techKey) + '><summary>技术详情</summary>' +
      '<div class="card-meta"><span class="chip outline wrap">' + esc(id) + '</span>' + (r.op_id ? '<span class="chip wrap">操作 ' + esc(r.op_id) + '</span>' : '') + (ids ? '<span class="chip">消息 ' + esc(ids) + '</span>' : '') + '<span class="chip">已核对 ' + esc(r.reconcile_attempts || 0) + ' 次</span>' + (r.feature ? '<span class="chip">来源 ' + esc(r.feature) + '</span>' : '') + '</div>' +
      '<pre class="receipt-raw">' + esc(r.detail || '—') + '</pre></details>';
    if (failedMode) {
      const reason = receiptReason(r);
      const copy = '<button class="mini-btn" data-action="receipt-copy" data-id="' + esc(id) + '" aria-label="复制诊断，回执 ' + esc(id) + '">复制诊断</button>';
      if (dismissedMode) {
        return '<article class="card receipt-card dismissed" data-mkey="receipt:' + esc(id) + '"><div class="rec-head"><span class="chip outline">已忽略</span><span class="chip outline">' + esc(reason.label) + '</span><b class="rec-channel">' + esc(feat) + '</b><span class="rec-target">' + esc(target) + '</span><span class="rec-time">' + esc(fmtWhen(r.created_at)) + '</span></div>' + tech + '<div class="card-actions">' + copy + '</div></article>';
      }
      const retryBtn = '<button class="mini-btn' + (reason.recheck === false ? '' : ' primary') + '" data-action="receipt-retry" data-id="' + esc(id) + '" aria-label="再核对一次 ' + esc(id) + '">再核对一次</button>';
      const dismissBtn = '<button class="mini-btn' + (reason.recheck === false ? ' primary' : '') + '" data-action="receipt-dismiss" data-id="' + esc(id) + '" aria-label="忽略未送达回执 ' + esc(id) + '">忽略</button>';
      const btn = reason.recheck === false ? dismissBtn + retryBtn : retryBtn + dismissBtn;
      return '<article class="card receipt-card ' + esc(reason.key) + '" data-mkey="receipt:' + esc(id) + '"><div class="rec-head"><span class="chip ' + (reason.tone === 'err' ? 'err' : 'warn') + '">' + esc(reason.label) + '</span><b class="rec-channel">' + esc(feat) + '</b><span class="rec-target">' + esc(target) + '</span><span class="rec-time">' + esc(fmtWhen(r.created_at)) + '</span></div>' +
        '<p class="rec-detail">' + esc(reason.human) + '</p>' +
        '<p class="rec-advice">建议：' + esc(reason.advice) + '</p>' +
        (preview ? '<div class="receipt-quote"><span>未送达的消息</span><p>' + esc(preview) + '</p></div>' : '') +
        tech +
        '<div class="card-actions">' + btn + copy + '</div></article>';
    }
    const isUnverified = r.status === 'unverified';
    const headChip = isUnverified ? '<span class="chip outline">已停止自动核对</span>' : '<span class="chip outline">核对中</span>';
    const detail = isUnverified
      ? '自动核对期内没有找到这条消息的送达凭据，系统已停止后台核对，不会再弹出提醒。它不代表消息一定没发出。'
      : '这条消息发送时没有立即拿到回执，系统正在后台自动查询核实（只查消息记录，不会重复发送），无需你手动确认。';
    const btns = '<button class="mini-btn primary" data-action="receipt-reconcile" data-id="' + esc(id) + '" aria-label="立即核对 ' + esc(id) + '">立即核对</button>' +
      '<button class="mini-btn" data-action="receipt-quiet" data-id="' + esc(id) + '" aria-label="不再提醒这条核对记录 ' + esc(id) + '">' + (isUnverified ? '忽略' : '不再提醒') + '</button>';
    return '<article class="card receipt-card ' + (isUnverified ? 'unverified' : 'pending-card unknown') + '" data-mkey="receipt:' + esc(id) + '"><div class="rec-head">' + headChip + '<b class="rec-channel">' + esc(feat) + '</b><span class="rec-target">' + esc(target) + '</span><span class="rec-time">' + esc(fmtWhen(r.created_at)) + '</span></div>' +
      '<p class="rec-detail">' + esc(detail) + '</p>' +
      (preview ? '<div class="receipt-preview"><p>' + esc(preview) + '</p></div>' : '') +
      tech +
      '<div class="card-actions">' + btns + '</div></article>';
  }
  function renderReceipts() {
    if (store.receipts === null) return '<div class="empty compact">正在读取核对中的记录…</div>';
    if (store.receiptsError) return '<div class="empty compact"><strong>读取失败</strong>' + esc(store.receiptsError) + '</div>';
    if (!store.receipts.length) return '<div class="empty compact">当前没有核对中的消息</div>';
    return '<div class="grid">' + store.receipts.map((r) => receiptCard(r, false)).join('') + '</div>';
  }
  function failedReasonGroups(items) {
    const map = {};
    for (const r of items || []) {
      const z = receiptReason(r);
      if (!map[z.key]) map[z.key] = { key: z.key, label: z.label, tone: z.tone, count: 0 };
      map[z.key].count += 1;
    }
    return Object.values(map).sort((a, b) => b.count - a.count);
  }
  function renderFailedReceipts() {
    if (store.failedReceipts === null) return '<div class="empty compact">正在读取失败回执…</div>';
    if (store.failedError) return '<div class="empty compact"><strong>读取失败回执出错</strong>' + esc(store.failedError) + '</div>';
    const items = store.failedReceipts || [];
    const groups = failedReasonGroups(items);
    if (store.failFilter !== 'all' && !groups.some((g) => g.key === store.failFilter)) store.failFilter = 'all';
    const current = store.failFilter;
    const shown = current === 'all' ? items : items.filter((r) => receiptReason(r).key === current);
    const chips = items.length > 1
      ? '<div class="filter-row fail-filter" role="tablist" aria-label="按失败原因筛选">' +
        [['all', '全部', items.length, ''], ...groups.map((g) => [g.key, g.label, g.count, g.tone])].map(([key, label, count, tone]) =>
          '<button class="segment-btn fail-chip' + (current === key ? ' active' : '') + (tone === 'err' ? ' tone-err' : '') + '" type="button" role="tab" aria-selected="' + (current === key) + '" data-action="failed-filter" data-key="' + esc(key) + '">' + esc(label) + ' ' + esc(count) + '</button>'
        ).join('') + '</div>'
      : '';
    const active = items.length
      ? chips + '<div class="grid">' + shown.map((r) => receiptCard(r, true)).join('') + '</div>'
      : '<div class="empty compact">没有待处理的未送达记录</div>';
    const dismissedCount = (store.failedDismissed || []).length;
    const dismissed = dismissedCount
      ? '<details class="dismissed-history" data-history="failed"' + dkeyAttr('history:failed', store.failedDismissedOpen) + '><summary>已忽略的历史失败 ' + dismissedCount + ' 条</summary>' +
        (store.failedDismissedOpen ? '<div class="grid" style="margin-top:8px">' + store.failedDismissed.map((r) => receiptCard(r, true, true)).join('') + '</div>' : '') + '</details>'
      : '';
    return active + dismissed;
  }
  function recoveryFailuresBanner() {
    const d = store.data || {};
    const failed = Number((d.receipts_summary && d.receipts_summary.failed) || 0);
    const unresolved = Number((d.receipts_summary && d.receipts_summary.unresolved) || 0);
    const groups = store.failedReceipts && store.failedReceipts.length ? failedReasonGroups(store.failedReceipts) : [];
    const breakdown = groups.length
      ? groups.slice(0, 4).map((g) => '<span class="chip ' + (g.tone === 'err' ? 'err' : 'warn') + '">' + esc(g.label) + ' ' + g.count + ' 条</span>').join('')
      : '';
    if (failed <= 0 && unresolved <= 0) {
      return '<div class="card recovery-alert recovery-ok" role="status" aria-live="polite"><div class="recovery-alert-head">' +
        '<span class="recovery-alert-icon ok" aria-hidden="true">✓</span>' +
        '<div class="recovery-alert-text"><div class="label">最近没有未送达的消息</div><div class="hint">发送记录都已确认送达；历史处理记录收在下方折叠区，不打扰正常使用。</div></div></div></div>';
    }
    const lead = failed > 0 && unresolved > 0 ? failed + ' 条消息未送达 · ' + unresolved + ' 条正在核对'
      : failed > 0 ? failed + ' 条消息发送失败' : unresolved + ' 条消息正在自动核对';
    const hint = failed > 0
      ? '下方按原因说明了每条消息为什么没发出去；可忽略不需要的旧记录（只收起提醒，不影响聊天，也不会重发）。'
      : '这些是发送时未立即拿到回执的消息，系统正在自动核对，不需要你手动确认；也可以点下方按钮查看进度或停止提醒。';
    return '<div class="card recovery-alert' + (failed > 0 ? '' : ' recovery-info') + '" role="status" aria-live="polite"><div class="recovery-alert-head">' +
      '<span class="recovery-alert-icon' + (failed > 0 ? '' : ' ok') + '" aria-hidden="true">' + (failed > 0 ? '!' : '…') + '</span>' +
      '<div class="recovery-alert-text"><div class="label">' + esc(lead) + '</div><div class="hint">' + esc(hint) + '</div>' +
      (breakdown ? '<div class="recovery-alert-groups">' + breakdown + '</div>' : '') + '</div>' +
      '<div class="recovery-alert-action"><button class="tonal-btn primary" type="button" data-action="' + (failed > 0 ? 'scroll-failed' : 'scroll-unresolved') + '">' + (failed > 0 ? '处理发送记录' : '查看核对记录') + '</button></div>' +
      '</div></div>';
  }
  function scrollToRecoverySection(selector) {
    requestAnimationFrame(() => {
      const bar = $('#topbar');
      if (bar) bar.classList.add('no-scroll-anim');
      scrollToSectionInstant(selector, true);
      requestAnimationFrame(() => requestAnimationFrame(() => { if (bar) bar.classList.remove('no-scroll-anim'); }));
    });
  }
  const TASK_PREVIEW_LIMIT = 8;
  function taskRowHtml(t) {
    const id = t.id || '';
    const active = !!t.active;
    const failures = Number(t.failures || 0);
    return '<article class="card task-card" data-mkey="task:' + esc(id) + '"><div class="rec-head"><span class="chip ' + (active ? 'ok' : 'outline') + '">' + (active ? '已启用' : '已停用') + '</span><b class="rec-channel">' + esc(t.feature || '—') + '</b></div>' +
      '<div class="card-meta"><span class="chip outline wrap" title="任务 ID">' + esc(id) + '</span><span class="chip">间隔 ' + esc(fmtEvery(t.every_seconds)) + '</span><span class="chip">下次 ' + esc(fmtWhen(t.next_run)) + '</span><span class="chip ' + (failures ? 'err' : '') + '">失败 ' + esc(failures) + ' 次</span></div>' +
      ((t.last_error || '') ? '<div class="task-error">最近错误：' + esc(t.last_error) + '</div>' : '') +
      '<div class="card-actions"><button class="mini-btn primary" data-action="task-run" data-id="' + esc(id) + '" aria-label="立即运行任务 ' + esc(id) + '">立即运行</button>' +
      '<button class="mini-btn" data-action="task-cancel" data-id="' + esc(id) + '" aria-label="停用任务 ' + esc(id) + '" ' + (active ? '' : 'disabled') + '>停用</button></div></article>';
  }
  function renderTasks() {
    if (store.tasks === null) return '<div class="empty compact">正在读取定时任务…</div>';
    if (store.tasksError) return '<div class="empty compact"><strong>读取定时任务失败</strong>' + esc(store.tasksError) + '</div>';
    const rows = store.tasks;
    if (!rows.length) return '<div class="empty compact">暂无定时任务</div>';
    // 失败与报错优先，其次启用中、按最近到期；默认只画前 8 条，避免上百个调度任务把页面撑到几万像素。
    const score = (t) => (Number(t.failures || 0) > 0 || t.last_error ? 0 : t.active ? 1 : 2);
    const sorted = rows.slice().sort((a, b) => score(a) - score(b) || Number(b.failures || 0) - Number(a.failures || 0) || Number(a.next_run || 0) - Number(b.next_run || 0) || String(a.id || '').localeCompare(String(b.id || '')));
    const expanded = !!store.tasksExpanded;
    const shown = expanded ? sorted : sorted.slice(0, TASK_PREVIEW_LIMIT);
    const activeCount = rows.filter((t) => t.active).length;
    const failedCount = rows.filter((t) => Number(t.failures || 0) > 0).length;
    const summary = '<div class="task-summary"><span class="task-summary-text"><b>' + rows.length + '</b> 个任务 · ' + activeCount + ' 个启用' + (failedCount ? ' · <b>' + failedCount + '</b> 个有失败记录' : '') + ' · ' + (expanded ? '已展开全部' : '先看最需要关注的 ' + shown.length + ' 个') + '</span>' +
      (rows.length > TASK_PREVIEW_LIMIT ? '<button type="button" class="mini-btn" data-action="tasks-toggle" aria-expanded="' + expanded + '">' + (expanded ? '收起任务' : '展开全部 ' + rows.length + ' 个') + '</button>' : '') + '</div>';
    return summary + '<div class="grid">' + shown.map(taskRowHtml).join('') + '</div>';
  }
  async function loadJobsData() {
    try {
      const res = await api('/api/jobs?limit=120');
      store.jobs = (res && res.jobs) || [];
      store.jobsSummary = (res && res.summary) || null;
      store.jobsError = '';
      store.dataRev += 1;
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
    return p2(d.getMonth() + 1) + '/' + p2(d.getDate()) + ' ' + p2(d.getHours()) + ':' + p2(d.getMinutes()) + ':' + p2(d.getSeconds());
  }
  const JOB_PAGE_SIZE = 24;
  function jobsFiltered() {
    const list = store.jobs || [];
    return list.filter((j) => {
      if (store.jobsFilter === 'all') return true;
      if (store.jobsFilter === 'active') return j.status === 'queued' || j.status === 'running';
      return j.status === store.jobsFilter;
    });
  }
  function jobCardHtml(j) {
    const id = j.id || '';
    const status = j.status || 'unknown';
    const started = Number(j.started_at || 0);
    const finished = Number(j.finished_at || 0);
    const duration = started && finished ? Math.max(0, finished - started) + ' ms' : '';
    const payloadKeys = j.payload && typeof j.payload === 'object' && !Array.isArray(j.payload) ? Object.keys(j.payload) : [];
    let payloadSize = 0;
    try { payloadSize = j.payload === null || j.payload === undefined ? 0 : JSON.stringify(j.payload).length; } catch {}
    const statusLabel = ({ queued: '排队中', running: '进行中', done: '已完成', failed: '未成功', cancelled: '已取消', expired: '已过期' })[status] || status;
    const pkg = pluginForFeature(j.feature);
    const featureName = pkg ? pkg.display_name : (j.feature || '后台任务');
    const kindLabel = ({ send: '发送消息', media: '媒体处理', http: '网络请求', model: 'AI 生成', ai: 'AI 生成', image: '图片处理', video: '视频处理', music: '音乐处理', search: '搜索', tick: '定时轮询', command: '指令动作', chat: '对话回复' })[j.kind] || '处理任务';
    let actions = '';
    if (status === 'queued' || status === 'running') actions += '<button class="mini-btn danger" data-action="job-cancel" data-id="' + esc(id) + '" aria-label="取消任务 ' + esc(featureName) + '">取消任务</button>';
    if (status === 'failed' || status === 'cancelled' || status === 'expired') actions += '<button class="mini-btn primary" data-action="job-retry" data-id="' + esc(id) + '" aria-label="重新尝试任务 ' + esc(featureName) + '">重新尝试</button>';
    let resultHtml = '';
    if (j.result !== null && j.result !== undefined && typeof j.result === 'object') {
      const keys = Object.keys(j.result);
      if (keys.length) resultHtml = '<div class="card-meta job-result">' + keys.slice(0, 6).map((k) => '<span class="chip outline">结果·' + esc(k) + '：' + esc(String(j.result[k]).slice(0, 40)) + '</span>').join('') + '</div>';
    }
    const metaBits = [
      '<span class="chip outline wrap">' + esc(id || '无编号') + '</span>',
      '<span class="chip">尝试 ' + esc(j.attempts || 0) + '/' + esc(j.max_attempts || 1) + '</span>',
      duration ? '<span class="chip">耗时 ' + esc(duration) + '</span>' : '',
      j.deadline_at ? '<span class="chip">截止 ' + esc(fmtJobTime(j.deadline_at)) + '</span>' : '',
      j.op_key ? '<span class="chip wrap">键 ' + esc(j.op_key) + '</span>' : '',
      '<span class="chip">类型 ' + esc(j.kind || '—') + '</span>'
    ].filter(Boolean).join('');
    const payload = payloadKeys.length || payloadSize
      ? '<details class="job-payload"' + dkeyAttr('job-payload:' + id) + '><summary>载荷摘要（' + payloadKeys.length + ' 个字段 · ' + payloadSize + ' 字节，正文不展开）</summary><pre>' + esc(payloadKeys.join(', ') || '(非对象载荷)') + '</pre></details>'
      : '';
    return '<article class="card job-card" data-job-id="' + esc(id) + '" data-mkey="job:' + esc(id) + '">' +
      '<div class="job-main">' +
        '<span class="chip job-status ' + jobStatusClass(status) + '">' + esc(statusLabel) + '</span>' +
        '<div class="job-copy"><b class="job-title">' + esc(featureName) + '</b><span class="job-kind">' + esc(kindLabel) + (duration ? ' · ' + esc(duration) : '') + '</span></div>' +
        '<time class="job-time">' + esc(fmtJobTime(j.created_at)) + '</time>' +
      '</div>' +
      (j.error ? '<div class="task-error">最近一次没有成功：' + esc(j.error) + '</div>' : '') +
      '<div class="job-foot">' +
        '<details class="job-tech"' + dkeyAttr('job-tech:' + id) + '><summary><span>技术详情</span><span class="job-tech-hint">编号、重试与载荷</span></summary>' +
          '<div class="job-tech-body"><div class="card-meta">' + metaBits + '</div>' + resultHtml + payload + '</div>' +
        '</details>' +
        (actions ? '<div class="job-actions">' + actions + '</div>' : '') +
      '</div>' +
    '</article>';
  }
  function renderJobs() {
    if (store.jobsError) return '<div class="page"><div class="empty"><strong>读取后台任务失败</strong>' + esc(store.jobsError) + '</div></div>';
    if (store.jobs === null) return '<div class="page"><div class="skeleton"></div><div class="skeleton"></div></div>';
    const jobs = store.jobs || [];
    const counts = (store.jobsSummary && store.jobsSummary.counts) || {};
    const active = Number(counts.queued || 0) + Number(counts.running || 0);
    const filters = [['all', '全部'], ['active', '进行中'], ['done', '已完成'], ['failed', '失败'], ['cancelled', '已取消'], ['expired', '已过期']];
    const countOf = (key) => {
      if (key === 'all') {
        const sum = ['queued', 'running', 'done', 'failed', 'cancelled', 'expired'].reduce((n, k) => n + Number(counts[k] || 0), 0);
        return sum || jobs.length;
      }
      if (key === 'active') return Number(counts.queued || 0) + Number(counts.running || 0) || jobs.filter((j) => j.status === 'queued' || j.status === 'running').length;
      return Number(counts[key] || 0) || jobs.filter((j) => j.status === key).length;
    };
    const filterRow = '<div class="jobs-filters" role="tablist" aria-label="任务筛选">' + filters.map(([key, label]) =>
      '<button class="segment-btn' + (store.jobsFilter === key ? ' active' : '') + '" data-action="jobs-filter" data-filter="' + key + '" role="tab" aria-selected="' + (store.jobsFilter === key) + '"><span>' + label + '</span><span class="job-filter-n">' + countOf(key) + '</span></button>').join('') + '</div>';
    const matched = jobsFiltered();
    const limit = Math.max(JOB_PAGE_SIZE, Number(store.jobsLimit) || JOB_PAGE_SIZE);
    const shown = matched.slice(0, limit);
    const remaining = matched.length - shown.length;
    const cards = shown.map(jobCardHtml).join('');
    const more = remaining > 0
      ? '<div class="jobs-more" data-jobs-more><button type="button" class="tonal-btn outline" data-action="jobs-more">再显示 ' + Math.min(JOB_PAGE_SIZE, remaining) + ' 条<span>剩余 ' + remaining + ' 条</span></button></div>'
      : '';
    const jobLabels = { queued: '排队', running: '运行中', done: '已完成', failed: '失败', cancelled: '已取消', expired: '已过期' };
    const metrics = ['queued', 'running', 'done', 'failed', 'cancelled', 'expired'].map((k) =>
      '<div class="metric-tile"><b>' + Number(counts[k] || 0) + '</b><span>' + jobLabels[k] + '</span></div>').join('');
    return '<div class="page jobs-page">' +
      '<header class="page-head"><div class="page-head-text"><h1 class="page-title" tabindex="-1">后台任务</h1><p class="page-sub">慢模型、媒体处理等需要等待的事情会排在这里；失败可以重新尝试，重启也不会丢。</p></div><div class="page-actions"><button class="mini-btn" data-action="jobs-refresh">刷新任务</button></div></header>' +
      '<div class="metric-grid jobs-metrics">' + metrics + '</div>' +
      filterRow +
      '<div class="section-head jobs-head"><h2>最近任务</h2><span data-jobs-count>显示 ' + shown.length + ' / 共 ' + matched.length + ' 条 · 进行中 ' + active + '</span></div>' +
      '<div class="job-list" data-job-list>' + (cards || '<div class="empty"><strong>暂无任务</strong>慢模型、媒体处理等长任务会在这里显示状态与恢复操作。</div>') + '</div>' +
      more +
    '</div>';
  }
  function renderRecovery() {
    const d = store.data; const doc = store.doctor || d.doctor || {};
    const conns = (d.satori && d.satori.connections) || [];
    const workers = d.workers || [];
    const errors = d.worker_errors || [];
    const connHtml = conns.length ? conns.map((c) => '<li><b>' + esc(c.login_id) + '</b> · ' + esc(c.platform) + '/' + esc(c.adapter) + ' · ' + (connLive(c) ? '在线' : '离线') + ' · epoch ' + esc(c.epoch) + '</li>').join('') : '<li>暂无连接</li>';
    const workerHtml = workers.length ? workers.map((w) => '<li><b>' + esc(w.feature) + '</b> v' + esc(w.version) + ' · pid ' + esc(w.pid) + ' · ' + (w.alive ? '运行中' : '已退出') + ' · inflight ' + esc(w.inflight) + '</li>').join('') : '<li>当前没有常驻插件进程（按需启动）</li>';
    const errHtml = errors.length ? errors.map((e) => '<li><b>' + esc(e.feature) + '</b> 连续失败 ' + esc(e.failures) + ' 次：' + esc(e.last_error) + '</li>').join('') : '<li>无故障记录</li>';
    const logs = (d.logs || []).slice(-80).join('\n');
    const failedCount = (store.failedReceipts && store.failedReceipts.length) || 0;
    const onlineCount = conns.filter(connLive).length;
    const bootText = '已稳定运行 ' + fmtUptime(d.host.uptime_seconds) + ' · ' + onlineCount + '/' + conns.length + ' 个账号在线';
    const pendingShown = (store.receipts && store.receipts.length) || 0;
    const pendingSummary = Number((d.receipts_summary && d.receipts_summary.unresolved) || 0);
    const pendingCount = Math.max(pendingShown, pendingSummary);
    const unverifiedCount = (store.unverifiedReceipts && store.unverifiedReceipts.length) || 0;
    const unverifiedHtml = unverifiedCount
      ? '<details class="unverified-history" data-history="unverified"' + dkeyAttr('history:unverified', store.unverifiedOpen) + '><summary>已停止自动核对的记录 ' + unverifiedCount + ' 条</summary>' +
        (store.unverifiedOpen ? '<p class="section-note">这些记录已停止后台自动核对，不再提醒；可手动核对一次或忽略收起。</p><div class="grid" style="margin-top:8px">' + store.unverifiedReceipts.map((r) => receiptCard(r, false)).join('') + '</div>' : '') + '</details>'
      : '';
    return '<div class="page">' +
      '<header class="page-head"><div class="page-head-text"><h1 class="page-title" tabindex="-1">运行状态</h1><p class="page-sub">' + esc(bootText) + ' · 消息送达、后台任务与诊断信息都在这页。</p></div><div class="page-actions"><button class="mini-btn" data-action="doctor-refresh">刷新状态</button></div></header>' +
      recoveryFailuresBanner() +
      '<section id="failed-section" aria-label="发送失败与处理"><div class="section-head"><h2 tabindex="-1">发送失败与处理</h2><div class="section-actions"><span>' + failedCount + ' 条</span>' + (failedCount ? '<button class="mini-btn" type="button" data-action="dismiss-all-failed" aria-label="忽略全部发送失败记录">忽略全部…</button>' : '') + '</div></div>' +
      (failedCount ? '<p class="section-note">「再核对一次」只查询平台消息记录确认是否已送达，不会重复发送；「忽略」只收起提醒，不删除聊天或插件数据。</p>' : '') +
      renderFailedReceipts() + '</section>' +
      '<section id="unresolved-section" aria-label="回执对账"><div class="section-head"><h2 tabindex="-1">回执对账</h2><div class="section-actions"><span>' + pendingCount + ' 条核对中</span>' + '<button class="mini-btn" type="button" data-action="reconcile-all" aria-label="全部核对：自动核对所有待确认记录"' + (pendingCount ? '' : ' disabled') + '>全部核对</button>' + (pendingCount ? '<button class="mini-btn" type="button" data-action="dismiss-all-scope" data-scope="pending" aria-label="核对中记录全部不再提醒">全部不再提醒…</button>' : '') + '</div></div>' +
      '<p class="section-note">这里只显示系统正在自动核实的记录，核对完成后会自动消失，不需要你手动确认。每条消息也可以单独「立即核对」或「不再提醒」。</p>' +
      renderReceipts() + '</section>' + unverifiedHtml +
      '<div class="card recovery-hero"><div class="switch-row"><div><div class="label">知微 v' + esc(d.host.version) + ' 运行正常' + (doc.ok ? '' : ' · 有提醒') + '</div><div class="hint" id="rec-host-hint">' + esc(bootText) + '</div></div><button class="mini-btn" data-action="doctor-refresh">刷新状态</button></div>' +
      '<details class="adv-details"' + dkeyAttr('adv:recovery-host') + '><summary>高级诊断信息（实例根与运行平台）</summary><div class="adv-body"><div class="info-grid"><div class="info-tile"><b>实例根</b><span>' + esc(d.host.instance_root) + '</span></div><div class="info-tile"><b>宿主摘要</b><span>' + esc((d.host.host_sha256 || '').slice(0, 16)) + '…</span></div><div class="info-tile"><b>平台</b><span>' + esc((doc.platform && (doc.platform.os + ' ' + doc.platform.arch + ' · 页 ' + doc.platform.page_size)) || '未知') + '</span></div><div class="info-tile"><b>宿主 PID</b><span>' + esc(d.host.pid) + ' · 已运行 ' + fmtUptime(d.host.uptime_seconds) + '</span></div></div></div></details></div>' +
      '<div class="section-head"><h2>定时任务</h2><span>' + ((store.tasks && store.tasks.length) || 0) + ' 个</span></div>' + renderTasks() +
      '<details class="adv-details recovery-adv"' + dkeyAttr('adv:recovery-platform') + '><summary>高级诊断（外部连接、插件进程、调度观测、故障与退避、最近日志与旧版迁移）</summary><div class="adv-body">' +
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
      (store.lastReconcile ? '<div class="hint" role="status" style="margin:6px 4px">最近一次核对：' + esc(store.lastReconcile) + '</div>' : '') +
      '<div class="section-head"><h2>最近日志（已脱敏）</h2><button class="mini-btn" data-action="logs-copy" aria-label="复制最近日志">复制</button></div><div class="log-panel" id="log-panel">' + esc(logs || '暂无日志') + '</div>' +
      '<div class="section-head"><h2>从 1.x 迁移</h2></div><div class="card"><p class="card-sub">旧版迁移已收进专门的「迁移与核验」向导，包含预览、备份与一键回退。</p><div class="card-actions"><button class="mini-btn" data-action="go-migrate">打开迁移与核验</button></div></div>' +
      '</div></details></div>';
  }

  /* ==================== 记忆搜索：长期聊天全文检索 ==================== */
  function memFmtInt(n) { return Number(n || 0).toLocaleString('zh-CN'); }
  function memoryClock(ts) {
    const n = Number(ts || 0); if (!n) return '—';
    const d = new Date((n + 8 * 3600) * 1000);
    return String(d.getUTCHours()).padStart(2, '0') + ':' + String(d.getUTCMinutes()).padStart(2, '0');
  }
  function memoryTime(ts) {
    const n = Number(ts || 0); if (!n) return '—';
    const d = new Date((n + 8 * 3600) * 1000);
    const nowYear = new Date((Date.now() + 8 * 3600 * 1000)).getUTCFullYear();
    const y = d.getUTCFullYear() === nowYear ? '' : d.getUTCFullYear() + '-';
    return y + String(d.getUTCMonth() + 1).padStart(2, '0') + '-' + String(d.getUTCDate()).padStart(2, '0') + ' ' + memoryClock(n);
  }
  function memoryBjToday(offsetDays = 0) {
    const d = new Date(Date.now() + (8 * 3600 + offsetDays * 86400) * 1000);
    return d.getUTCFullYear() + '-' + String(d.getUTCMonth() + 1).padStart(2, '0') + '-' + String(d.getUTCDate()).padStart(2, '0');
  }
  function memoryDayEpoch(day, endOfDay) {
    if (!/^\d{4}-\d{2}-\d{2}$/.test(String(day || ''))) return null;
    const parts = String(day).split('-').map(Number);
    const base = Date.UTC(parts[0], parts[1] - 1, parts[2]) / 1000 - 8 * 3600;
    return endOfDay ? base + 86400 : base;
  }
  function memoryAvatar(sender, id) {
    const text = String(sender || id || '?').trim() || '?';
    const first = Array.from(text)[0] || '?';
    let h = 0; for (const ch of String(id || text)) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
    return '<span class="mem-avatar c' + (h % 4) + '" aria-hidden="true">' + esc(first.toUpperCase()) + '</span>';
  }
  function memorySender(r) {
    const s = String(r.sender || '').trim();
    return s || ('用户 ' + (r.user_id || '?'));
  }
  function memorySourceLabel(r) {
    const group = String(r.group_name || '').trim();
    const channel = String(r.channel_name || '').trim();
    const ch = String(r.channel_id || '');
    if (r.group_id) return group || channel || ('群 ' + r.group_id);
    if (channel) return channel;
    if (ch.startsWith('private:')) return '私聊 ' + ch.slice(8);
    if (ch.endsWith('@chatroom')) return '群 ' + ch.replace(/@chatroom$/, '');
    return ch ? ('会话 ' + ch) : '未知会话';
  }
  function memoryDateBounds(mem) {
    if (mem.range === 'custom') {
      return [mem.sinceDay ? memoryDayEpoch(mem.sinceDay, false) : null, mem.untilDay ? memoryDayEpoch(mem.untilDay, true) : null];
    }
    const days = { '7': 7, '30': 30, '365': 365 }[mem.range];
    if (!days) return [null, null];
    return [memoryDayEpoch(memoryBjToday(-(days - 1)), false), null];
  }
  function memoryHasFilters(mem) {
    return !!(mem.group || mem.user || (mem.kind && mem.kind !== 'all') || mem.range !== 'all' || (mem.range === 'custom' && (mem.sinceDay || mem.untilDay)));
  }
  function memoryGroupLabel(g) {
    const id = String((g && g.channel_id) || '');
    const name = String((g && g.name) || '').trim();
    if (name) return name;
    if (id.startsWith('private:')) return '私聊 ' + id.slice(8);
    if (id.endsWith('@chatroom')) return '群 ' + id.replace(/@chatroom$/, '');
    return '会话 ' + id;
  }
  function memoryFilterSummary(mem) {
    const bits = [];
    if (mem.group) {
      const g = (mem.groups || []).find((x) => x.channel_id === mem.group);
      bits.push('会话：' + (g ? memoryGroupLabel(g) : mem.group));
    }
    if (mem.user) {
      const u = (mem.users || []).find((x) => x.user_id === mem.user);
      bits.push('成员：' + (u && u.name ? u.name : mem.user));
    }
    if (mem.kind && mem.kind !== 'all') {
      const labels = { text: '纯文字', image: '带图片', voice: '带语音', video: '带视频', reply: '带回复', mention: '带 @' };
      bits.push('类型：' + (labels[mem.kind] || mem.kind));
    }
    if (mem.range === 'custom') {
      if (mem.sinceDay || mem.untilDay) bits.push('日期：' + (mem.sinceDay || '最早') + ' → ' + (mem.untilDay || '最新'));
    } else if (mem.range !== 'all') {
      const labels = { '7': '近 7 天', '30': '近 30 天', '365': '近一年' };
      bits.push('时间：' + (labels[mem.range] || mem.range));
    }
    return bits.join(' · ');
  }
  function memoryFilterParams(mem) {
    const p = new URLSearchParams();
    if (mem.q.trim()) p.set('q', mem.q.trim());
    if (mem.group) p.set('channel', mem.group);
    if (mem.user) p.set('user', mem.user);
    if (mem.kind && mem.kind !== 'all') p.set('kind', mem.kind);
    const [since, until] = memoryDateBounds(mem);
    if (since != null) p.set('since', String(since));
    if (until != null) p.set('until', String(until));
    return p;
  }
  function renderMemoryUserOptions(mem) {
    const current = mem.user || '';
    let opts = '';
    if (!mem.group) opts += '<option value="">先选会话再筛成员</option>';
    else if (mem.usersLoading) opts += '<option value="">正在读取成员…</option>';
    else if (!(mem.users || []).length) opts += '<option value="">该会话暂无成员记录</option>';
    else opts += '<option value="">全部成员</option>';
    if (mem.group && !mem.usersLoading) {
      opts += (mem.users || []).map((u) => {
        const name = (u.name || '').trim() || ('用户 ' + u.user_id);
        return '<option value="' + esc(u.user_id) + '"' + (current === u.user_id ? ' selected' : '') + '>' + esc(name) + '（' + esc(u.count) + '）</option>';
      }).join('');
    }
    return opts;
  }
  function renderMemory() {
    const mem = store.mem;
    const groupsLoaded = mem.groups !== null;
    const groupOpts = (groupsLoaded
      ? '<option value="">全部会话</option>' + (mem.groups || []).map((g) => {
          const label = memoryGroupLabel(g) + '（' + memFmtInt(g.count) + ' 条）';
          return '<option value="' + esc(g.channel_id) + '"' + (mem.group === g.channel_id ? ' selected' : '') + '>' + esc(label) + '</option>';
        }).join('')
      : '<option value="">正在读取会话…</option>');
    const kinds = [['all', '全部类型'], ['text', '纯文字'], ['image', '带图片'], ['voice', '带语音'], ['video', '带视频'], ['reply', '带回复'], ['mention', '带 @']];
    const ranges = [['all', '不限时间'], ['7', '近 7 天'], ['30', '近 30 天'], ['365', '近一年'], ['custom', '自定义日期']];
    const kindOpts = kinds.map(([v, l]) => '<option value="' + v + '"' + (mem.kind === v ? ' selected' : '') + '>' + l + '</option>').join('');
    const rangeOpts = ranges.map(([v, l]) => '<option value="' + v + '"' + (mem.range === v ? ' selected' : '') + '>' + l + '</option>').join('');
    const hasFilters = memoryHasFilters(mem);
    const customHidden = mem.range !== 'custom';
    return '<div class="page mem-page">' +
      '<header class="page-head"><div class="page-head-text"><h1 class="page-title" tabindex="-1">记忆</h1><p class="page-sub">在全部会话的历史消息里按相关度查找；支持关键词、整句、成员与类型筛选，点开任意一条可以看当时的上下文。</p></div></header>' +
      '<div class="card mem-search-card">' +
        '<label class="mem-search-field" for="mem-q">' +
          '<span class="mem-search-ico" aria-hidden="true"><svg class="ico" aria-hidden="true"><use href="#i-search"/></svg></span>' +
          '<input id="mem-q" type="search" class="mem-input" placeholder="搜聊天记录：关键词、句子或名字…" autocomplete="off" enterkeyhint="search" aria-label="搜索聊天记录" value="' + esc(mem.q) + '">' +
          '<button type="button" id="mem-clear" class="mem-clear" data-action="mem-clear" aria-label="清空搜索词" ' + (mem.q ? '' : 'hidden') + '><svg class="ico" aria-hidden="true"><use href="#i-close"/></svg></button>' +
        '</label>' +
        '<div class="mem-filter-grid">' +
          '<label class="mem-filter"><span>会话</span><select id="mem-group" class="mem-select" aria-label="按会话筛选" ' + (groupsLoaded ? '' : 'disabled') + '>' + groupOpts + '</select></label>' +
          '<label class="mem-filter"><span>成员</span><select id="mem-user" class="mem-select" aria-label="按成员筛选" ' + (mem.group ? '' : 'disabled') + '>' + renderMemoryUserOptions(mem) + '</select></label>' +
          '<label class="mem-filter"><span>类型</span><select id="mem-kind" class="mem-select" aria-label="按消息类型筛选">' + kindOpts + '</select></label>' +
          '<label class="mem-filter"><span>时间</span><select id="mem-range" class="mem-select" aria-label="按时间范围筛选">' + rangeOpts + '</select></label>' +
        '</div>' +
        '<div class="mem-filter-grid mem-custom-dates" ' + (customHidden ? 'hidden' : '') + '>' +
          '<label class="mem-filter"><span>开始日期</span><input id="mem-since" type="date" class="mem-select" aria-label="开始日期" value="' + esc(mem.sinceDay) + '"></label>' +
          '<label class="mem-filter"><span>结束日期（含当天）</span><input id="mem-until" type="date" class="mem-select" aria-label="结束日期" value="' + esc(mem.untilDay) + '"></label>' +
        '</div>' +
        '<div class="mem-filter-active" ' + (hasFilters ? '' : 'hidden') + '><span>' + esc(memoryFilterSummary(mem)) + '</span><button type="button" class="mem-clear-link" data-action="mem-clear-filters">清除筛选</button></div>' +
        (mem.facetsError ? '<p class="mem-inline-err" role="status">筛选列表读取失败：' + esc(mem.facetsError) + '（仍可直接搜索）</p>' : '') +
      '</div>' +
      '<div id="mem-results" class="mem-results" aria-live="polite">' + renderMemoryResults() + '</div>' +
    '</div>';
  }
  function memoryFlagsHtml(r) {
    const bits = [];
    bits.push('<span class="chip outline">' + esc(platformName(r.platform)) + '</span>');
    const f = Number(r.flags || 0);
    if (f & 1) bits.push('<span class="chip">图片' + (Number(r.image_count || 0) > 1 ? ' ×' + Number(r.image_count) : '') + '</span>');
    if (f & 16) bits.push('<span class="chip">动图</span>');
    if (f & 4) bits.push('<span class="chip">语音</span>');
    if (f & 8) bits.push('<span class="chip">视频</span>');
    if (f & 32) bits.push('<span class="chip">表情</span>');
    if (f & 2) bits.push('<span class="chip">回复</span>');
    if (f & 64) bits.push('<span class="chip">@</span>');
    return bits.join('');
  }
  function memorySnippetHtml(r) {
    const pieces = Array.isArray(r.snippet) ? r.snippet : [];
    if (!pieces.length) return esc(r.text || '');
    return pieces.map((p) => {
      if (!p) return '';
      const txt = esc(p.text || '');
      return p.hit ? '<mark class="mem-hit">' + txt + '</mark>' : txt;
    }).join('');
  }
  function renderMemoryContext(anchor, data) {
    const msgs = data.messages || [];
    const rows = msgs.map((m) => {
      let text = String(m.text || '').trim();
      if (!text) {
        const f = Number(m.flags || 0);
        if (f & 1) text = '[图片' + (Number(m.image_count || 0) > 1 ? ' ×' + Number(m.image_count) : '') + ']';
        else if (f & 4) text = '[语音]';
        else if (f & 8) text = '[视频]';
        else text = '[非文字消息]';
      }
      return '<div class="mem-ctx-row' + (m.hit ? ' hit' : '') + '"><span class="mem-ctx-time">' + esc(memoryClock(m.ts)) + '</span><span class="mem-ctx-who">' + esc(memorySender(m)) + '</span><span class="mem-ctx-text">' + esc(text) + '</span></div>';
    }).join('');
    return '<div class="mem-ctx"><div class="mem-ctx-head"><span>当时的上下文 · ' + msgs.length + ' 条</span><button type="button" class="mem-ctx-close" data-action="mem-toggle" data-id="' + esc(anchor.id) + '">收起</button></div><div class="mem-ctx-rows">' + rows + '</div></div>';
  }
  function renderMemoryHit(r, idx, mem) {
    const id = String(r.id);
    const open = mem.expanded === id;
    const sender = memorySender(r);
    const source = memorySourceLabel(r);
    let ctx = '';
    if (open) {
      const data = mem.contexts[id];
      if (mem.contextLoading === id || !data) ctx = '<div class="mem-ctx"><div class="mem-ctx-loading">正在翻阅上下文…</div></div>';
      else if (data.__error) ctx = '<div class="mem-ctx"><div class="mem-ctx-error">读取上下文失败：' + esc(data.__error) + ' <button type="button" class="mini-btn" data-action="mem-retry-ctx" data-id="' + esc(id) + '">重试</button></div></div>';
      else ctx = renderMemoryContext(r, data);
    }
    return '<article class="mem-card' + (open ? ' open' : '') + (mem.activeIdx === idx ? ' active' : '') + '" role="listitem" data-mem-idx="' + idx + '">' +
      '<button type="button" class="mem-open" data-action="mem-toggle" data-id="' + esc(id) + '" aria-expanded="' + (open ? 'true' : 'false') + '">' +
        '<span class="mem-head">' + memoryAvatar(sender, r.user_id || id) +
          '<span class="mem-who"><b class="mem-name">' + esc(sender) + '</b><span class="mem-source">' + esc(source) + '</span></span>' +
          '<span class="mem-time">' + esc(memoryTime(r.ts)) + '</span>' +
        '</span>' +
        '<span class="mem-snippet">' + memorySnippetHtml(r) + '</span>' +
        '<span class="mem-meta">' + memoryFlagsHtml(r) + '</span>' +
      '</button>' + ctx + '</article>';
  }
  function renderMemoryResults() {
    const mem = store.mem;
    const idx = mem.index || {};
    const html = [];
    const pending = Number(idx.pending_estimate || 0);
    if (idx.building || pending > 0) {
      const total = Math.max(1, Number(idx.source_max_id || 0));
      const pct = Math.min(100, Math.max(0, Math.round(Number(idx.high_water || 0) / total * 100)));
      html.push('<div class="card mem-building" role="status"><div class="mem-building-head"><b>正在整理记忆索引</b><span>' + pct + '%</span></div><div class="mem-progress" aria-hidden="true"><span style="width:' + pct + '%"></span></div><p class="hint">已整理 ' + memFmtInt(idx.indexed_rows) + ' 条，共约 ' + memFmtInt(idx.source_max_id) + ' 条；后台进行，不影响聊天。整理期间可先搜索已覆盖的部分，完成后会自动刷新结果。</p></div>');
    }
    if (!mem.q.trim()) {
      const totalIndexed = Number(idx.indexed_rows || 0);
      const groupCount = (mem.groups || []).length;
      html.push('<div class="card mem-welcome"><div class="mem-welcome-mark" aria-hidden="true"><svg class="ico" aria-hidden="true"><use href="#i-search"/></svg></div>' +
        '<div class="mem-welcome-text"><h2>搜搜聊过的内容</h2><p>在全部会话的历史消息里按相关度查找，支持关键词、整句、成员与图片/语音/回复筛选；点开任意一条可以展开当时的上下文。</p>' +
        '<div class="mem-welcome-meta">' +
          (totalIndexed ? '<span class="chip ok">已索引 ' + memFmtInt(totalIndexed) + ' 条消息</span>' : '<span class="chip outline">' + (Number(idx.source_max_id || 0) > 0 ? '索引还没建立' : '还没有可搜索的消息') + '</span>') +
          (groupCount ? '<span class="chip">覆盖 ' + groupCount + ' 个会话</span>' : '') +
          (idx.updated_at ? '<span class="chip outline">更新于 ' + esc(memoryTime(idx.updated_at)) + '</span>' : '') +
          (idx.size_bytes ? '<span class="chip outline">索引 ' + fmtSize(idx.size_bytes) + '</span>' : '') +
        '</div>' +
        '<p class="mem-shortcut-hint">输入任意关键词开始搜索；按 <kbd>/</kbd> 聚焦搜索框，<kbd>↑</kbd> <kbd>↓</kbd> 选择结果，<kbd>Enter</kbd> 展开上下文，<kbd>Esc</kbd> 收起。</p></div></div>');
      return html.join('');
    }
    if (mem.facetsError) html.push('<p class="mem-inline-err">筛选列表读取失败：' + esc(mem.facetsError) + '</p>');
    if (mem.loading && !mem.results) {
      html.push('<div class="mem-summary" role="status"><span>正在搜索…</span></div><div class="mem-skeletons" aria-hidden="true"><div class="skeleton mem-skeleton"></div><div class="skeleton mem-skeleton"></div><div class="skeleton mem-skeleton"></div></div>');
      return html.join('');
    }
    if (mem.error) {
      html.push('<div class="card mem-error" role="alert"><b>搜索暂时失败</b><p>' + esc(mem.error) + '</p><div class="card-actions"><button type="button" class="mini-btn primary" data-action="mem-retry">重试</button></div></div>');
      return html.join('');
    }
    const rows = mem.results || [];
    const summary = [];
    summary.push('显示 ' + memFmtInt(rows.length) + ' 条' + (mem.hasMore ? '（还有更多）' : ''));
    if (typeof mem.elapsed === 'number') summary.push(mem.elapsed + ' ms');
    if (mem.relaxed) summary.push('未找到同时包含全部词的消息，已放宽为任一匹配');
    html.push('<div class="mem-summary" role="status"><span>' + esc(summary.join(' · ')) + '</span>' + (mem.loading ? '<span class="mem-searching" aria-label="搜索中"><span class="spinner mem-spinner"></span></span>' : '') + '</div>');
    if (!rows.length) {
      const emptyTitle = mem.termsEmpty ? ('「' + esc(mem.lastQuery || mem.q.trim()) + '」都是常见虚词') : ('没有找到包含「' + esc(mem.lastQuery || mem.q.trim()) + '」的消息');
      const emptyHint = mem.termsEmpty ? '换一个更有意义的词试试，比如一个名词、名字或半句话。' : '可以换个更短的关键词或减少筛选条件再试；消息正文、运行时错误与系统回复也会被检索。';
      html.push('<div class="card mem-empty"><b>' + emptyTitle + '</b><p>' + emptyHint + '</p><div class="card-actions">' +
        (memoryHasFilters(mem) ? '<button type="button" class="mini-btn primary" data-action="mem-clear-filters">清除筛选</button>' : '') +
        '<button type="button" class="mini-btn" data-action="mem-clear">清空搜索词</button></div></div>');
    } else {
      html.push('<div class="mem-list" role="list"' + (mem.loading ? ' aria-busy="true"' : '') + '>' + rows.map((r, i) => renderMemoryHit(r, i, mem)).join('') + '</div>');
      if (mem.hasMore || mem.loadingMore) {
        html.push('<div class="mem-more"><button type="button" class="tonal-btn outline" data-action="mem-more" ' + (mem.loadingMore ? 'disabled' : '') + '>' + (mem.loadingMore ? '正在读取…' : '加载更多') + '</button></div>');
      }
    }
    return html.join('');
  }
  function updateMemoryResults() {
    const box = document.getElementById('mem-results');
    if (!box) return;
    box.innerHTML = renderMemoryResults();
    const activeInput = document.activeElement;
    if (store.tab === 'memory' && (!activeInput || activeInput.id === 'mem-q' || activeInput === document.body)) {
      /* 输入期间不动焦点与滚动，仅替换结果区 */
    }
  }
  function memoryScheduleSearch(immediate = false) {
    const mem = store.mem;
    const btn = document.getElementById('mem-clear');
    if (btn) btn.hidden = !mem.q;
    clearTimeout(mem.searchTimer);
    if (!mem.q.trim()) {
      mem.searchTimer = setTimeout(() => { mem.searchTimer = null; memoryFetchSearch(0, false); }, 0);
      return;
    }
    mem.searchTimer = setTimeout(() => { mem.searchTimer = null; memoryFetchSearch(0, false); }, immediate ? 0 : 160);
  }
  async function memoryFetchSearch(offset, append) {
    const mem = store.mem;
    const q = mem.q.trim();
    if (!q) {
      mem.seq += 1;
      mem.results = null; mem.error = ''; mem.loading = false; mem.loadingMore = false; mem.expanded = null; mem.activeIdx = -1; mem.lastQuery = ''; mem.termsEmpty = false;
      updateMemoryResults();
      return;
    }
    const seq = ++mem.seq;
    if (append) mem.loadingMore = true; else { mem.loading = true; mem.loadingMore = false; mem.error = ''; mem.expanded = null; mem.activeIdx = -1; mem.contexts = {}; }
    updateMemoryResults();
    const p = memoryFilterParams(mem);
    p.set('limit', '20');
    p.set('offset', String(offset));
    try {
      const res = await api('/api/search?' + p.toString());
      if (seq !== mem.seq) return;
      if (append && Array.isArray(mem.results)) mem.results = mem.results.concat(res.results || []);
      else mem.results = res.results || [];
      mem.hasMore = !!res.has_more;
      mem.relaxed = !!res.relaxed;
      mem.elapsed = Number(res.elapsed_ms || 0);
      mem.index = res.index || mem.index;
      mem.lastQuery = res.query || q;
      mem.termsEmpty = Array.isArray(res.terms) && res.terms.length === 0 && !!q;
      mem.loading = false; mem.loadingMore = false; mem.error = '';
      updateMemoryResults();
      memoryPollIndex();
    } catch (e) {
      if (seq !== mem.seq) return;
      mem.loading = false; mem.loadingMore = false;
      mem.error = (e && e.message) || String(e);
      updateMemoryResults();
    }
  }
  function memoryLoadMore() {
    const mem = store.mem;
    if (mem.loadingMore || mem.loading || !mem.hasMore) return;
    memoryFetchSearch((mem.results || []).length, true);
  }
  function memoryRefocus(id) {
    const el = document.querySelector('.mem-open[data-id="' + String(id).replace(/"/g, '\\"') + '"]');
    if (el) { try { el.focus({ preventScroll: true }); } catch {} }
  }
  async function memoryToggleContext(id) {
    const mem = store.mem;
    const key = String(id);
    if (mem.expanded === key) { mem.expanded = null; updateMemoryResults(); return; }
    mem.expanded = key;
    if (!mem.contexts[key]) {
      mem.contextLoading = key;
      updateMemoryResults();
      try {
        mem.contexts[key] = await api('/api/search/context?id=' + encodeURIComponent(key) + '&before=12&after=12');
      } catch (e) {
        mem.contexts[key] = { __error: (e && e.message) || String(e) };
      }
      if (mem.contextLoading === key) mem.contextLoading = '';
    }
    updateMemoryResults();
    if (mem.expanded === key) memoryRefocus(key);
  }
  function memoryRetryContext(id) {
    const mem = store.mem;
    delete mem.contexts[String(id)];
    mem.contextLoading = '';
    memoryToggleContext(id);
  }
  function memoryClearQuery() {
    const mem = store.mem;
    mem.q = ''; mem.seq += 1; clearTimeout(mem.searchTimer); mem.searchTimer = null;
    mem.results = null; mem.error = ''; mem.loading = false; mem.loadingMore = false; mem.expanded = null; mem.activeIdx = -1; mem.lastQuery = ''; mem.termsEmpty = false;
    const inp = document.getElementById('mem-q'); if (inp) { inp.value = ''; try { inp.focus({ preventScroll: true }); } catch {} }
    const btn = document.getElementById('mem-clear'); if (btn) btn.hidden = true;
    updateMemoryResults();
  }
  async function loadMemory(force = false) {
    const mem = store.mem;
    if (force || mem.groups === null) {
      try {
        const [facets, status] = await Promise.all([api('/api/search/facets'), api('/api/search/status')]);
        mem.groups = facets.groups || [];
        mem.index = facets.index || status.index || mem.index;
        mem.facetsError = '';
        store.dataRev += 1;
      } catch (e) {
        if (mem.groups === null) mem.groups = [];
        mem.facetsError = (e && e.message) || String(e);
      }
    }
    if (store.tab === 'memory') render(true);
    if (mem.q.trim() && (force || mem.results === null)) memoryFetchSearch(0, false);
    memoryPollIndex();
  }
  function memoryPollIndex() {
    const mem = store.mem;
    if (mem.pollTimer) { clearTimeout(mem.pollTimer); mem.pollTimer = null; }
    const idx = mem.index || {};
    const needs = !!(idx.building || Number(idx.pending_estimate || 0) > 0 || (Number(idx.indexed_rows || 0) === 0 && Number(idx.source_max_id || 0) > 0));
    if (!needs || store.tab !== 'memory') return;
    mem.pollTimer = setTimeout(async () => {
      mem.pollTimer = null;
      if (store.tab !== 'memory') return;
      const wasBuilding = !!(mem.index && (mem.index.building || Number(mem.index.pending_estimate || 0) > 0));
      try {
        const r = await api('/api/search/status');
        mem.index = r.index || mem.index;
        if (store.tab === 'memory') updateMemoryResults();
      } catch {}
      const now = mem.index || {};
      const still = !!(now.building || Number(now.pending_estimate || 0) > 0);
      if (wasBuilding && !still && mem.q.trim() && mem.results !== null) {
        memoryFetchSearch(0, false);
        return;
      }
      memoryPollIndex();
    }, 1800);
  }
  function memorySetGroup(value) {
    const mem = store.mem;
    const val = value || '';
    if (mem.group === val) return;
    mem.group = val; mem.user = ''; mem.users = []; mem.results = null; mem.expanded = null; mem.error = ''; mem.activeIdx = -1; mem.contexts = {};
    mem.seq += 1;
    mem.usersLoading = !!val;
    mem.loading = !!mem.q.trim(); mem.loadingMore = false;
    if (store.tab === 'memory') render(true);
    if (val) {
      api('/api/search/facets?channel_id=' + encodeURIComponent(val)).then((f) => {
        if (mem.group !== val) return;
        mem.users = f.users || [];
        mem.usersLoading = false;
        mem.index = f.index || mem.index;
        if (store.tab === 'memory') render(true);
      }).catch(() => {
        if (mem.group !== val) return;
        mem.users = []; mem.usersLoading = false;
        if (store.tab === 'memory') render(true);
      });
    }
    if (mem.q.trim()) memoryFetchSearch(0, false);
  }
  function memoryClearFilters() {
    const mem = store.mem;
    mem.group = ''; mem.user = ''; mem.users = []; mem.kind = 'all'; mem.range = 'all'; mem.sinceDay = ''; mem.untilDay = '';
    mem.results = null; mem.expanded = null; mem.error = ''; mem.activeIdx = -1; mem.contexts = {}; mem.seq += 1; mem.loading = !!mem.q.trim(); mem.loadingMore = false;
    if (store.tab === 'memory') render(true);
    if (mem.q.trim()) memoryFetchSearch(0, false);
  }
  function syncMemoryFilters() {
    const mem = store.mem;
    const box = document.querySelector('.mem-filter-active');
    if (box) {
      const has = memoryHasFilters(mem);
      box.hidden = !has;
      box.innerHTML = '<span>' + esc(memoryFilterSummary(mem)) + '</span><button type="button" class="mem-clear-link" data-action="mem-clear-filters">清除筛选</button>';
    }
    const custom = document.querySelector('.mem-custom-dates');
    if (custom) custom.hidden = mem.range !== 'custom';
  }
  function memoryFilterChanged(reRender) {
    const mem = store.mem;
    mem.results = null; mem.expanded = null; mem.error = ''; mem.activeIdx = -1; mem.contexts = {};
    mem.loading = !!mem.q.trim(); mem.loadingMore = false;
    if (reRender && store.tab === 'memory') render(true);
    else if (store.tab === 'memory') syncMemoryFilters();
    if (mem.q.trim()) memoryFetchSearch(0, false);
  }
  function memoryMoveActive(delta) {
    const mem = store.mem;
    const rows = mem.results || [];
    if (!rows.length) return;
    let next = mem.activeIdx;
    if (next < 0) next = delta > 0 ? 0 : rows.length - 1;
    else next = Math.max(0, Math.min(rows.length - 1, next + delta));
    mem.activeIdx = next;
    document.querySelectorAll('#mem-results .mem-card').forEach((el, i) => {
      const on = i === next;
      el.classList.toggle('active', on);
      const btn = el.querySelector('.mem-open');
      if (btn) { if (on) btn.setAttribute('aria-current', 'true'); else btn.removeAttribute('aria-current'); }
    });
    const card = document.querySelector('#mem-results .mem-card[data-mem-idx="' + next + '"]');
    if (card) { try { card.scrollIntoView({ block: 'nearest' }); } catch {} }
  }
  document.addEventListener('input', (e) => {
    if (!e.target || e.target.id !== 'mem-q') return;
    store.mem.q = e.target.value || '';
    memoryScheduleSearch(false);
  });
  document.addEventListener('change', (e) => {
    const el = e.target; if (!el || !el.id) return;
    const mem = store.mem;
    if (el.id === 'mem-group') memorySetGroup(el.value);
    else if (el.id === 'mem-user') { mem.user = el.value || ''; memoryFilterChanged(false); }
    else if (el.id === 'mem-kind') { mem.kind = el.value || 'all'; memoryFilterChanged(false); }
    else if (el.id === 'mem-range') { mem.range = el.value || 'all'; if (mem.range !== 'custom') { mem.sinceDay = ''; mem.untilDay = ''; } memoryFilterChanged(true); }
    else if (el.id === 'mem-since') { mem.sinceDay = el.value || ''; memoryFilterChanged(false); }
    else if (el.id === 'mem-until') { mem.untilDay = el.value || ''; memoryFilterChanged(false); }
  });
  document.addEventListener('keydown', (e) => {
    if (store.tab !== 'memory' || store.sheet || store.confirmResolver) return;
    const target = e.target;
    const isInput = target && target.id === 'mem-q';
    if (e.key === '/' && !isInput && !(target && /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName || ''))) {
      const inp = document.getElementById('mem-q');
      if (inp) { e.preventDefault(); inp.focus({ preventScroll: true }); try { inp.select(); } catch {} }
      return;
    }
    if (isInput) {
      if (e.key === 'ArrowDown') { e.preventDefault(); memoryMoveActive(1); return; }
      if (e.key === 'ArrowUp') { e.preventDefault(); memoryMoveActive(-1); return; }
      if (e.key === 'Enter') {
        e.preventDefault();
        if (store.mem.searchTimer) { clearTimeout(store.mem.searchTimer); store.mem.searchTimer = null; memoryFetchSearch(0, false); return; }
        const row = (store.mem.results || [])[store.mem.activeIdx];
        if (row) memoryToggleContext(row.id);
        return;
      }
      if (e.key === 'Escape') {
        if (store.mem.q) { e.preventDefault(); memoryClearQuery(); }
        else { e.preventDefault(); target.blur(); }
        return;
      }
    }
    if (e.key === 'Escape' && store.mem.expanded) { e.preventDefault(); store.mem.expanded = null; updateMemoryResults(); return; }
    const card = target && target.closest && target.closest('.mem-card');
    if (card && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) {
      e.preventDefault();
      const cards = Array.from(document.querySelectorAll('#mem-results .mem-card'));
      const idx = cards.indexOf(card);
      const next = cards[Math.max(0, Math.min(cards.length - 1, idx + (e.key === 'ArrowDown' ? 1 : -1)))];
      if (next) { store.mem.activeIdx = Array.from(document.querySelectorAll('#mem-results .mem-card')).indexOf(next); const b = next.querySelector('.mem-open'); if (b) b.focus({ preventScroll: true }); }
    }
  });

  /* ==================== 统一设置 / 配置中心 / 日志 / 审计 / 迁移 / 备份 ==================== */
  function settingsDirty() { return !!store.settingsForm && JSON.stringify(store.settingsForm) !== store.settingsInitial; }
  const MODULE_LABELS = { satori_qq: '知弦 QQ 模块', satori_wx: '知言微信模块' };
  const isKnownModule = (m) => Object.prototype.hasOwnProperty.call(MODULE_LABELS, String(m || '').trim());
  const moduleLabel = (m) => MODULE_LABELS[String(m || '').trim()] || (String(m || '').trim() || '本机模块');
  const isModuleFollow = (b) => !!b && b.protocol === 'satori' && isKnownModule(b.module) && !String(b.url || '').trim();
  function newAccount(bots) {
    let n = bots.length + 1;
    while (bots.some((b) => b.id === 'bot' + n)) n++;
    return { id: 'bot' + n, enabled: true, protocol: 'satori', url: '', module: '', token: '', token_set: false, token_clear: false, _new: true };
  }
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
      prefixes: Array.isArray(s.command_prefix) ? s.command_prefix.map(String) : [],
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
      bots: (s.bots || []).map((b) => ({ id: b.id, enabled: !!b.enabled, protocol: b.protocol || 'satori', url: b.url || '', module: b.module || '', token: '', token_set: !!b.token_set, token_clear: false, _new: false })),
    };
    // 空实例可直接输入服务地址。空白行也属于基线，改外观或前缀不会创建账号。
    if (!form.bots.length) form.bots.push(newAccount([]));
    store.settingsForm = form;
    store.settingsInitial = JSON.stringify(form);
  }
  function settingsField(path, value) {
    if (!store.settingsForm || !path) return;
    const parts = path.split('.');
    let obj = store.settingsForm;
    for (const part of parts.slice(0, -1)) {
      if (!Object.hasOwn(obj, part)) return;
      obj = obj[part];
    }
    const key = parts.at(-1);
    if (!Object.hasOwn(obj, key)) return;
    obj[key] = value;
    if (value && /^bots\.\d+\.token$/.test(path)) {
      const m = path.match(/^bots\.(\d+)\.token$/);
      const bot = m && store.settingsForm.bots[Number(m[1])];
      if (bot) bot.token_clear = false;
    }
    if (value && (path === 'gf.enable_blacklist' || path === 'gf.enable_whitelist')) {
      const other = key === 'enable_blacklist' ? 'enable_whitelist' : 'enable_blacklist';
      obj[other] = false;
      const box = $('[data-sf-check="gf.' + other + '"]'); if (box) box.checked = false;
    }
    if (path.startsWith('channels.')) {
      const count = uniq(splitList(obj.white).concat(splitList(obj.black))).length;
      setText($('[data-scope="' + CSS.escape(parts[1]) + '"] small'), count ? '限制 ' + count + ' 个会话' : '不限');
    }
    const el = $('[data-sf="' + CSS.escape(path) + '"]');
    if (el && el.hasAttribute('aria-invalid')) {
      el.removeAttribute('aria-invalid'); el.classList.remove('error');
      el.parentElement.querySelector('.field-error')?.remove();
    }
    syncSettingsSave();
  }
  function syncSettingsSave() {
    const bar = $('#settings-save'); if (!bar) return;
    const dirty = settingsDirty();
    const start = store.settingsTab === 'connections' && !store.settings.settings.bots.length;
    bar.hidden = !dirty && !start;
    $('#settings-dirty').hidden = !dirty;
    const btn = bar.querySelector('[data-action="save-settings"]');
    btn.disabled = !dirty;
    const ready = store.settingsForm.bots.some((b) => b.enabled && b.protocol === 'satori');
    setText(btn, store.settingsTab === 'connections' && ready ? '保存并连接' : '保存设置');
    bar.querySelector('[data-action="reset-settings-form"]').hidden = !dirty;
  }
  async function loadSettings(silent = false, force = false) {
    if (store.settingsSaving || (!force && settingsDirty())) return;
    const request = store.settingsRequest = (store.settingsRequest || 0) + 1;
    const snapshot = JSON.stringify(store.settingsForm);
    if (!silent) setBusy(1);
    try {
      const res = await api('/api/settings');
      if (store.settingsRequest !== request || JSON.stringify(store.settingsForm) !== snapshot) return;
      store.settings = res;
      if (!silent || !store.settingsForm) buildSettingsForm();
      store.settingsError = '';
      store.dataRev += 1;
      if (store.tab === 'settings') render(true);
    } catch (e) {
      if (store.settingsRequest !== request) return;
      store.settingsError = e.message || String(e);
      if (store.tab === 'settings') render(true);
    } finally { if (!silent) setBusy(-1); }
  }
  // 仅发送改过的字段，避免把另一个页面的调整、已有多前缀或本地更新地址写回旧值。
  function settingsPayload() {
    const f = store.settingsForm, base = JSON.parse(store.settingsInitial);
    const body = {};
    if (JSON.stringify(f.prefixes) !== JSON.stringify(base.prefixes)) body.command_prefix = uniq(f.prefixes.map((p) => String(p).trim()).filter(Boolean));
    for (const group of ['gf', 'update', 'console', 'channels']) {
      const changes = {};
      for (const [k, v] of Object.entries(f[group])) {
        if (JSON.stringify(v) === JSON.stringify(base[group][k])) continue;
        if (group === 'channels') {
          const white = uniq(splitList(v.white)), black = uniq(splitList(v.black));
          changes[k] = { white, black, remove: !white.length && !black.length };
        } else if (k === 'repositories') changes[k] = uniq(v.split(/\r?\n/).map((line) => line.trim()).filter(Boolean));
        else if (k === 'blacklist' || k === 'whitelist') changes[k] = uniq(splitList(v));
        else if (k === 'port' || k === 'jitter_seconds' || k === 'check_interval_minutes') changes[k] = Number(v);
        else if (k === 'dev_assets') changes[k] = v.trim() || null;
        else changes[k] = v;
      }
      if (Object.keys(changes).length) body[group === 'gf' ? 'global_filter' : group] = changes;
    }
    if (JSON.stringify(f.bots) !== JSON.stringify(base.bots)) {
      body.bots = f.bots.map((b) => ({
        id: b.id.trim(), enabled: b.enabled, protocol: b.protocol, url: b.url.trim(),
        module: b.module.trim(), ...(b.token_clear ? { token_clear: true } : {}),
        ...(b.token.trim() ? { token: b.token.trim() } : {}),
      }));
    }
    return body;
  }
  function settingsIssue(body) {
    if (body.bots) {
      const ids = new Set();
      for (const [idx, b] of body.bots.entries()) {
        const row = 'bots.' + idx + '.';
        if (!/^[a-zA-Z0-9_.-]{1,32}$/.test(b.id)) return ['connections', row + 'id', '请用 1 至 32 位英文字母、数字、下划线、点或短横线命名。'];
        if (ids.has(b.id)) return ['connections', row + 'id', '这个标识已被其他账号使用。'];
        ids.add(b.id);
        const old = store.settings.settings.bots.find((x) => x.id === b.id);
        if (b.protocol !== 'satori') continue;
        if (!b.url) {
          if (isKnownModule(b.module)) continue;
          if (old && old.url === b.url && old.enabled === b.enabled && (old.module || '') === (b.module || '')) continue;
          return ['connections', row + 'url', '请填写 Satori 服务地址，或在高级选项里填写本机模块 satori_qq / satori_wx。'];
        }
        if (old && old.url === b.url && old.enabled === b.enabled && (old.module || '') === (b.module || '')) continue;
        let u;
        try { u = new URL(b.url); } catch {}
        if (!u || !/^https?:\/\//.test(b.url) || /\s/.test(b.url) || b.url.length > 512) return ['connections', row + 'url', '请填写以 http:// 或 https:// 开头的完整服务地址。'];
        if (u.username || u.password || u.hash || u.search) return ['connections', row + 'url', '服务地址只填基础路径，请把凭据单独填在令牌栏。'];
        if (/\/v1(?:\/events)?\/?$/.test(u.pathname)) return ['connections', row + 'url', '请去掉末尾的 /v1 或 /v1/events，知微会自动补全。'];
      }
    }
    if (Array.isArray(body.command_prefix) && (!body.command_prefix.length || body.command_prefix.length > 8 || body.command_prefix.some((p) => !p || [...p].length > 8))) return ['general', 'prefixes', '请保留 1 至 8 个前缀，每个最多 8 个字符。'];
    const limits = [['console', 'port', 1, 65535], ['update', 'jitter_seconds', 0, 86400], ['update', 'check_interval_minutes', 5, 10080]];
    for (const [group, key, min, max] of limits) {
      const val = body[group]?.[key];
      if (val !== undefined && (!store.settingsForm[group][key] || !Number.isInteger(val) || val < min || val > max)) return ['general', group + '.' + key, '请输入 ' + min + ' 至 ' + max + ' 的整数。'];
    }
    return null;
  }
  function showSettingsIssue([tab, path, message]) {
    if (store.settingsTab !== tab) { store.settingsTab = tab; render(true); }
    if (path === 'prefixes') {
      const pin = $('[data-prefix-input]');
      const err = $('#prefix-error');
      if (err) { err.textContent = message; err.hidden = false; }
      if (pin) {
        pin.classList.add('error'); pin.setAttribute('aria-invalid', 'true');
        pin.focus({ preventScroll: true }); pin.scrollIntoView({ block: 'center' });
      } else toast(message, true);
      return;
    }
    const input = $('[data-sf="' + CSS.escape(path) + '"]');
    if (!input) { toast(message, true); return; }
    const fold = input.closest('details'); if (fold) fold.open = true;
    input.parentElement.querySelector('.field-error')?.remove();
    input.insertAdjacentHTML('afterend', '<div class="field-error" role="alert">' + esc(message) + '</div>');
    input.classList.add('error'); input.setAttribute('aria-invalid', 'true');
    input.focus({ preventScroll: true }); input.scrollIntoView({ block: 'center' });
  }
  async function saveSettings() {
    if (store.settingsSaving || !settingsDirty()) return;
    const body = settingsPayload();
    const issue = settingsIssue(body);
    if (issue) { showSettingsIssue(issue); return; }
    store.settingsRequest = (store.settingsRequest || 0) + 1;
    store.settingsSaving = true;
    const page = $('.settings-page'); if (page) page.inert = true;
    setBusy(1);
    try {
      const res = await api('/api/settings', { method: 'POST', body });
      store.settings = res; store.settingsBackup = res.backup || null;
      store.settingsError = ''; buildSettingsForm();
      if (store.tab === 'settings') render(true);
      toast(res.restart_required ? '已保存，控制台改动将在重启后生效' : res.satori_restarted ? '账号已保存，正在刷新连接' : '设置已保存');
      await refresh(true);
    } finally {
      store.settingsSaving = false; if (page) page.inert = false;
      setBusy(-1);
    }
  }
  function connStateLabel(c) {
    const on = connLive(c);
    const linking = !on && !!(c && c.online);
    return { on, linking, label: on ? '在线' : linking ? '连接中' : '离线' };
  }
  function accountAvatarHtml(c, extra = '') {
    const plat = platformName(c && c.platform);
    const key = /微信/.test(plat) || /wx|wechat/i.test(String(c && c.platform || '') + ' ' + String(c && c.adapter || '')) ? 'wechat' : (/QQ/i.test(plat) ? 'qq' : 'other');
    const initial = plat === '微信' ? '微' : plat === 'QQ' ? 'Q' : (plat[0] || '?');
    const src = c && c.avatar ? accountAvatarSrc(c) : '';
    return '<span class="account-avatar plat-' + key + (extra ? ' ' + extra : '') + '" aria-hidden="true"><span class="account-avatar-fallback">' + esc(initial) + '</span>' + (src ? '<img class="account-avatar-img" src="' + esc(src) + '" alt="" loading="lazy" decoding="async">' : '') + '</span>';
  }
  function botPlatformGuess(b) {
    const tok = [b && b.module, b && b.id, b && b.url].join(' ').toLowerCase();
    if (/qq|satori[-_]?qq|red/.test(tok)) return 'red';
    if (/wx|wechat|satori[-_]?wx/.test(tok)) return 'wechat';
    return '';
  }
  function botMatchConn(b) {
    const conns = (store.data && store.data.satori && store.data.satori.connections) || [];
    if (!conns.length || !b) return null;
    const cleanUrl = (u) => String(u || '').trim().replace(/\/+$/, '');
    const norm = (s) => String(s || '').toLowerCase().replace(/[^a-z0-9]+/g, '');
    const configured = ((store.settings && store.settings.settings && store.settings.settings.bots) || []).find((x) => x.id === b.id) || {};
    const bUrl = cleanUrl(b.url) || cleanUrl(configured.module_status && configured.module_status.endpoint);
    const bTok = norm([b.module, b.id, b.url, configured.module_status && configured.module_status.endpoint].join(' '));
    const exact = bUrl && conns.find((c) => cleanUrl(c.endpoint) === bUrl);
    if (exact) return exact;
    if (/qq|red/.test(bTok)) {
      const hit = conns.find((c) => /qq|red/i.test(norm([c.adapter, c.platform, c.login_id].join(' '))));
      if (hit) return hit;
    }
    if (/wx|wechat/.test(bTok)) {
      const hit = conns.find((c) => /wx|wechat/i.test(norm([c.adapter, c.platform, c.login_id].join(' '))));
      if (hit) return hit;
    }
    const guess = botPlatformGuess(b);
    return guess ? conns.find((c) => { const p = String(c.platform || '').toLowerCase(); return p === guess || (guess === 'red' && p === 'qq') || (guess === 'wechat' && p === 'wx'); }) || null : null;
  }
  function accountStatus() {
    const accounts = (store.settings.settings.bots || []).filter((b) => b.enabled && b.protocol === 'satori' && (b.url || isKnownModule(b.module)));
    const conns = (store.data && store.data.satori && store.data.satori.connections) || [];
    const active = conns.filter(connLive);
    const title = active.length ? active.length + ' 个账号在线' : conns.length ? '账号连接中' : accounts.length ? '等待连接' : '还没有启用的连接';
    const note = active.length ? (active.length === conns.length ? '全部连接运行正常，消息收发已就绪' : '部分账号尚未就绪，知微会自动重试')
      : accounts.length ? '正在等待适配器响应；本机模块账号会自动读取端口与令牌，知微会自动重试。'
      : '打开本机模块账号的开关，或添加 Satori 服务地址，保存后即可自动连接。';
    const rows = conns.length ? conns.map((c) => {
      const st = connStateLabel(c);
      const plat = platformName(c.platform);
      const id = c.self_id || (String(c.login_id || '').split(':').slice(1).join(':') || c.login_id || '等待账号信息');
      const name = String(c.name || c.nick || '').trim();
      const main = name && name !== id ? plat + ' · ' + name : plat + ' · ' + id;
      const sub = [name && name !== id ? id : '', c.adapter || 'Satori', String(c.endpoint || '').replace(/^https?:\/\//, '').replace(/\/$/, '')].filter(Boolean).join(' · ');
      return '<div class="live-account">' + accountAvatarHtml(c) + '<div class="live-account-copy"><b>' + esc(main) + '</b><small>' + esc(sub) + '</small></div>' +
        '<span class="account-state' + (st.on ? ' on' : st.linking ? ' linking' : '') + '"><i></i>' + st.label + '</span></div>';
    }).join('') : '<div class="live-account empty"><div class="live-account-copy"><b>' + (accounts.length ? '正在等待适配器响应' : '还没有启用的连接') + '</b><small>' + (accounts.length ? '确认适配器已登录，保存后会自动连接' : '添加一个 QQ 或微信 Satori 账号开始使用') + '</small></div></div>';
    return '<div class="account-status-head"><div class="account-status-title"><b>' + esc(title) + '</b><p>' + esc(note) + '</p></div>' +
      (accounts.length ? '<button type="button" class="mini-btn" data-action="reconnect-bots" title="重新连接所有已保存的账号">重连全部</button>' : '') + '</div>' +
      '<div class="live-account-list" aria-label="账号连接状态">' + rows + '</div>';
  }
  function refreshAccountStatus() {
    if (store.tab !== 'settings' || store.settingsTab !== 'connections') return;
    const box = $('#account-status'); if (!box) return;
    const html = accountStatus();
    if (box.innerHTML !== html) box.innerHTML = html;
  }
  function renderAccounts(f, s) {
    const first = !s.bots.length;
    const rows = f.bots.map((b, idx) => {
      const path = 'bots.' + idx + '.';
      const saved = (s.bots || []).find((x) => x.id === b.id) || (s.bots || [])[idx] || {};
      const conn = botMatchConn(b);
      const guess = conn ? String(conn.platform || '').toLowerCase() : botPlatformGuess(b);
      const plat = conn ? platformName(conn.platform) : (guess === 'red' || guess === 'qq' ? 'QQ' : (guess === 'wechat' || guess === 'wx' ? '微信' : ''));
      const isNew = b._new || (first && idx === 0);
      const heading = isNew ? (plat ? '连接' + plat + '账号' : '连接第一个账号') : (plat ? plat + ' 账号' : b.id);
      const moduleAuto = isModuleFollow(b);
      const moduleStat = saved.module_status || null;
      const st = conn ? connStateLabel(conn) : null;
      let badge = st ? '<span class="account-state' + (st.on ? ' on' : st.linking ? ' linking' : '') + '"><i></i>' + st.label + '</span>'
        : '<span class="account-state"><i></i>' + (b.enabled ? '待连接' : '已停用') + '</span>';
      if (moduleAuto && b.enabled && moduleStat && (!moduleStat.readable || !moduleStat.installed || moduleStat.disabled)) {
        badge = '<span class="account-state warn"><i></i>' + (!moduleStat.readable ? '需授权' : !moduleStat.installed ? '未检测到' : '模块已关') + '</span>';
      }
      let moduleNote = '';
      if (moduleAuto) {
        const label = moduleLabel(b.module);
        let text = '自动跟随' + label + '：端口与令牌实时读取，模块里改了令牌也无需手抄。';
        let warn = false;
        if (!b.enabled) text = label + ' 连接已停用，打开开关后会默认自动连接。';
        else if (moduleStat) {
          if (!moduleStat.readable) { text = label + ' 暂时读不到设置：' + (moduleStat.detail || '请检查 Termux 的 root 授权') + '。'; warn = true; }
          else if (!moduleStat.installed) { text = '未检测到' + label + '，安装并启用模块后会自动连接。'; warn = true; }
          else if (moduleStat.disabled) { text = label + ' 已在 root 管理器中关闭，打开模块后会恢复连接。'; warn = true; }
          else text = '自动跟随' + label + ' · ' + String(moduleStat.endpoint || '').replace(/^https?:\/\//, '') + ' · ' + (moduleStat.token_set ? '令牌自动读取' : '无需令牌') + '；手动填写令牌可覆盖。';
        }
        moduleNote = '<p class="bot-module-note' + (warn ? ' warn' : '') + '"><svg class="ico ico-sm" aria-hidden="true"><use href="#i-plug"/></svg><span>' + esc(text) + '</span></p>';
      }
      const tokenState = moduleAuto
        ? (b.token_set ? '已填写自定义令牌，留空不改' : '留空自动跟随模块令牌')
        : (b.token_set ? '已保存，留空不变' : '适配器未设置时可留空');
      const tokenTitle = moduleAuto ? '访问令牌 <small>可选 · 留空自动跟随模块</small>' : '访问令牌 <small>可选</small>';
      const tokenChip = b.token_clear
        ? '<span class="token-chip cleared">保存后改为跟随模块</span>'
        : (b.token_set ? '<span class="token-chip">' + (moduleAuto ? '已覆盖' : '已保存') + '</span>' : '');
      const clearTok = moduleAuto && b.token_set && !b.token_clear
        ? '<button type="button" class="token-chip token-clear" data-action="clear-bot-token" data-idx="' + idx + '">改用模块令牌</button>' : '';
      const urlLabel = moduleAuto ? 'Satori 服务地址 <small>留空自动跟随模块</small>' : 'Satori 服务地址';
      const urlPlaceholder = isKnownModule(b.module) ? '留空自动跟随' + moduleLabel(b.module) + '（默认 ' + (b.module === 'satori_wx' ? '5601' : '3001') + ' 端口）' : 'http://127.0.0.1:3001';
      const avatarHtml = conn ? accountAvatarHtml(conn) : '<span class="account-avatar plat-' + (guess === 'wechat' || guess === 'wx' ? 'wechat' : guess === 'red' || guess === 'qq' ? 'qq' : 'other') + '" aria-hidden="true"><span class="account-avatar-fallback">' + (plat === '微信' ? '微' : plat === 'QQ' ? 'Q' : (b._new || first ? '+' : '?')) + '</span></span>';
      return '<article class="bot-row" data-bot-id="' + esc(b.id) + '" data-module-follow="' + (moduleAuto ? '1' : '0') + '">' +
        '<div class="bot-row-head"><div class="bot-identity">' + avatarHtml +
          '<div class="bot-identity-copy"><h3>' + esc(heading) + '</h3><small><code>' + esc(b.id) + '</code> · Satori' + (moduleAuto ? ' · ' + esc(moduleLabel(b.module)) : '') + (conn && conn.name ? ' · ' + esc(conn.name) : '') + '</small></div></div>' +
          '<div class="bot-row-controls">' + badge +
          (first && idx === 0 ? '' : '<label class="switch"><input type="checkbox" data-sf-check="' + path + 'enabled" ' + (b.enabled ? 'checked' : '') + ' aria-label="启用 ' + esc(b.id) + '"><span class="track"></span><span class="thumb"></span></label>') + '</div></div>' +
        moduleNote +
        (isNew ? '<p>' + (plat ? '登录' + plat + '的 Satori 适配器后，把适配器提供的地址与令牌填在这里。' : '本机装了知弦或知言模块时，只要在高级选项填写模块名（satori_qq / satori_wx）并留空地址，保存后会自动读取模块端口与令牌。') + '</p>' : '') +
        '<div class="form-grid">' +
          '<div class="form-row"><label for="bot-url-' + idx + '">' + urlLabel + '</label><input class="input" type="url" autocomplete="off" spellcheck="false" id="bot-url-' + idx + '" data-sf="' + path + 'url" value="' + esc(b.url) + '" placeholder="' + esc(urlPlaceholder) + '"></div>' +
          '<div class="form-row"><label for="bot-token-' + idx + '">' + tokenTitle + tokenChip + clearTok + '</label><input class="input" id="bot-token-' + idx + '" type="password" autocomplete="new-password" data-sf="' + path + 'token" placeholder="' + tokenState + '"></div></div>' +
        '<details class="adv-details"><summary>高级选项 · 标识、协议与模块</summary><div class="adv-body"><div class="form-grid">' +
          '<div class="form-row"><label for="bot-id-' + idx + '">本机标识</label><input class="input" id="bot-id-' + idx + '" data-sf="' + path + 'id" value="' + esc(b.id) + '" ' + (b._new ? '' : 'readonly') + '></div>' +
          '<div class="form-row"><label for="bot-proto-' + idx + '">协议</label><select class="input" id="bot-proto-' + idx + '" data-sf="' + path + 'protocol">' + ['satori', 'console'].map((p) => '<option value="' + p + '" ' + (b.protocol === p ? 'selected' : '') + '>' + (p === 'satori' ? 'Satori' : 'Console · 不连接') + '</option>').join('') + '</select></div>' +
          '<div class="form-row"><label for="bot-mod-' + idx + '">适配器模块</label><input class="input" id="bot-mod-' + idx + '" data-sf="' + path + 'module" value="' + esc(b.module) + '" placeholder="本机模块 satori_qq / satori_wx"></div>' +
        '</div><p>本机标识用来区分多个连接。保存后无法更名。填写 satori_qq 或 satori_wx 且地址留空时，自动跟随本机模块端口与令牌。</p>' +
        (first && idx === 0 ? '' : '<button class="mini-btn danger" data-action="remove-bot" data-idx="' + idx + '">移除账号</button>') + '</div></details></article>';
    }).join('');
    return '<div class="section-head"><h2>Satori 账号</h2>' +
      (!first ? '<button class="mini-btn" data-action="add-bot">添加账号</button>' : '') + '</div>' +
      (!first ? '<div id="account-status" role="status">' + accountStatus() + '</div>' : '') +
      '<div class="account-grid">' + rows + '</div><p class="settings-note">' +
      (first ? '保存后知微会自动连接，在这里显示头像与在线状态。' : '修改账号并保存会重新连接全部账号；本机模块账号留空地址即可自动跟随，手动填写的令牌优先生效。') + '</p>';
  }
  /* ---------- 会话范围编辑：全局过滤 / 功能黑白名单 ---------- */
  function parseScopeValue(raw) {
    const original = String(raw == null ? '' : raw).trim();
    if (!original) return null;
    let platform = '', kind = '', id = original.split('|')[0];
    const parts = id.split(':');
    const lower = (x) => String(x || '').toLowerCase();
    if (parts.length >= 3 && ['group', 'private', 'user'].includes(lower(parts[1]))) {
      platform = lower(parts[0]); kind = lower(parts[1]) === 'group' ? 'group' : 'private'; id = parts.slice(2).join(':');
    } else if (parts.length === 2 && ['group', 'private', 'user'].includes(lower(parts[0]))) {
      kind = lower(parts[0]) === 'group' ? 'group' : 'private'; id = parts[1];
    } else if (parts.length === 2 && ['red', 'wechat', 'wx', 'qq'].includes(lower(parts[0]))) {
      platform = lower(parts[0]); kind = 'group'; id = parts[1];
    } else {
      if (/@chatroom$/i.test(id)) { kind = 'group'; platform = platform || 'wechat'; }
      else if (/^(wxid_|gh_)/i.test(id)) { kind = 'private'; platform = platform || 'wechat'; }
      else if (/^private:/i.test(id)) { kind = 'private'; id = id.slice(8); }
      else if (/^user:/i.test(id)) { kind = 'private'; id = id.slice(5); }
      else if (/^group:/i.test(id)) { kind = 'group'; id = id.slice(6); }
      else if (/^\d+$/.test(id)) { kind = 'group'; platform = platform || 'red'; }
      else kind = kind || 'group';
    }
    if (platform === 'qq') platform = 'red';
    if (platform === 'wx') platform = 'wechat';
    if (!['red', 'wechat'].includes(platform)) platform = platform && platform !== 'all' ? platform : '';
    return { raw: original, platform, kind: kind || 'group', id: id.trim() };
  }
  function scopeCanonical(raw) {
    const p = parseScopeValue(raw);
    if (!p) return '';
    return p.platform ? p.platform + ':' + (p.kind === 'group' ? 'group' : 'private') + ':' + p.id : p.id;
  }
  function sameScopeValue(a, b) {
    const pa = parseScopeValue(a), pb = parseScopeValue(b);
    if (!pa || !pb) return String(a) === String(b);
    if (pa.id !== pb.id) return false;
    if (pa.kind !== pb.kind) return false;
    return !pa.platform || !pb.platform || pa.platform === pb.platform;
  }
  function scopeDirKey(platform, kind, id) { return (platform || '') + ':' + (kind === 'group' ? 'group' : 'private') + ':' + id; }
  function scopeDirIndex() { return store.dirIndex || {}; }
  async function loadScopeDirectory() {
    if (store.dirLoading) return;
    if (Date.now() - (store.dirAt || 0) < 120000 && Object.keys(scopeDirIndex()).length) return;
    store.dirLoading = true;
    try {
      const [g, f] = await Promise.all([
        api('/api/directory?action=groups&limit=1000').catch(() => ({ items: [] })),
        api('/api/directory?action=friends&limit=1000').catch(() => ({ items: [] })),
      ]);
      const out = {};
      for (const res of [g, f]) for (const it of (res.items || [])) {
        const rawPlat = String(it.platform || '').toLowerCase();
        const platform = rawPlat === 'wx' ? 'wechat' : (rawPlat === 'qq' ? 'red' : rawPlat);
        const kind = it.kind === 'group' ? 'group' : 'private';
        const id = String(it.channel_id || it.id || '');
        if (!id) continue;
        const label = String(it.name || it.nick || id).trim() || id;
        const rec = { name: label, platform, kind, id };
        out[scopeDirKey(platform, kind, id)] = rec;
        if (!out[scopeDirKey('', kind, id)]) out[scopeDirKey('', kind, id)] = rec;
        if (!out['id:' + id]) out['id:' + id] = rec;
      }
      store.dirIndex = out; store.dirAt = Date.now();
      refreshScopeLabels();
    } catch {} finally { store.dirLoading = false; }
  }
  function scopeValueInfo(raw) {
    const p = parseScopeValue(raw);
    if (!p) return { raw: String(raw || ''), platform: '', kind: 'group', id: String(raw || ''), platLabel: '', kindLabel: '群聊', label: String(raw || '') };
    const platLabel = p.platform === 'red' ? 'QQ' : p.platform === 'wechat' ? '微信' : (p.platform ? p.platform : '');
    const kindLabel = p.kind === 'private' ? '私聊' : '群聊';
    const idx = scopeDirIndex();
    const hit = idx[scopeDirKey(p.platform, p.kind, p.id)] || idx[scopeDirKey('', p.kind, p.id)] || idx['id:' + p.id];
    let label = hit && hit.name ? hit.name : '';
    if (!label) {
      if (p.kind === 'group' && /@chatroom$/i.test(p.id)) label = p.id.replace(/@chatroom$/i, '');
      else if (p.kind === 'group' && /^\d+$/.test(p.id)) label = (platLabel ? platLabel + '群 ' : '群 ') + p.id;
      else if (p.kind === 'private') label = (platLabel ? platLabel + '私聊 ' : '私聊 ') + p.id;
      else label = p.id;
    }
    return { ...p, platLabel, kindLabel, label };
  }
  function refreshScopeLabels() {
    document.querySelectorAll('[data-scope-chip]').forEach((chip) => {
      const info = scopeValueInfo(chip.dataset.raw || '');
      const lab = chip.querySelector('[data-scope-label]'); if (lab) lab.textContent = info.label;
      const platEl = chip.querySelector('.scope-tag-plat');
      if (platEl) platEl.textContent = info.platLabel ? info.platLabel + ' · ' + info.kindLabel : info.kindLabel;
    });
  }
  function scopeChipHtml(raw, ctx) {
    const info = scopeValueInfo(raw);
    const cls = info.platform === 'wechat' ? 'wechat' : (info.platform === 'red' ? 'qq' : 'plain');
    const showId = info.label !== info.id && !(info.kind === 'private' && info.label.includes(info.id));
    return '<span class="scope-tag plat-' + cls + '" data-scope-chip data-raw="' + esc(raw) + '" title="' + esc(info.id) + '">' +
      '<span class="scope-tag-plat">' + esc(info.platLabel ? info.platLabel + ' · ' + info.kindLabel : info.kindLabel) + '</span>' +
      '<span class="scope-tag-name" data-scope-label>' + esc(info.label) + '</span>' +
      (showId ? '<code class="scope-tag-id">' + esc(info.id) + '</code>' : '') +
      '<button type="button" class="scope-tag-x" data-action="scope-remove" data-kind="' + esc(ctx.kind || '') + '" data-feature="' + esc(ctx.feat || '') + '" data-side="' + esc(ctx.side || '') + '" data-raw="' + esc(raw) + '" aria-label="移除 ' + esc(info.label) + '">×</button></span>';
  }
  function scopeListOf(kind, feat = '', side = '') {
    if (!store.settingsForm) return [];
    if (feat) {
      const v = store.settingsForm.channels && store.settingsForm.channels[feat];
      return v ? splitList(v[side]) : [];
    }
    const gf = store.settingsForm.gf || {};
    return splitList(kind === 'blacklist' ? gf.blacklist : gf.whitelist);
  }
  function scopePathOf(kind, feat = '', side = '') {
    return feat ? 'channels.' + feat + '.' + side : 'gf.' + kind;
  }
  function scopeEditorHtml(kind, feat = '', side = '') {
    const list = scopeListOf(kind, feat, side);
    const isChannel = !!feat;
    const title = isChannel ? (side === 'white' ? '白名单' : '黑名单') : (kind === 'blacklist' ? '黑名单' : '白名单');
    const label = isChannel ? (side === 'white' ? '只响应这些会话' : '排除这些会话') : (kind === 'blacklist' ? '忽略这些群聊和私聊' : '只响应这些群聊，私聊不受限制');
    const chips = list.length ? list.map((raw) => scopeChipHtml(raw, { kind, feat, side })).join('') : '<div class="scope-empty-inline">' + (isChannel ? (side === 'white' ? '留空表示全部会话；点下方按钮挑群或手动添加。' : '尚未添加要排除的会话。') : (kind === 'blacklist' ? '还没有忽略任何会话，全部群聊与私聊都会响应。' : '还没有添加白名单群聊。')) + '</div>';
    const pid = 'scope-' + (isChannel ? 'ch-' + feat + '-' + side : 'gf-' + kind);
    const baseAttrs = 'data-pick-apply="settings-scope" data-scope-kind="' + esc(kind) + '" data-scope-feature="' + esc(feat) + '" data-scope-side="' + esc(side || '') + '"';
    return '<div class="scope-editor' + (isChannel ? ' in-channel' : '') + '" data-scope-editor data-kind="' + esc(kind) + '" data-feature="' + esc(feat) + '" data-side="' + esc(side || '') + '" id="' + esc(pid) + '">' +
      (isChannel ? '' : '<div class="scope-editor-head"><div><h3>' + esc(title) + '</h3><div class="hint">' + esc(label) + '</div></div>' +
        '<label class="switch"><input type="checkbox" data-sf-check="gf.enable_' + esc(kind) + '" ' + ((store.settingsForm.gf || {})['enable_' + kind] ? 'checked' : '') + ' aria-label="启用' + esc(title) + '"><span class="track"></span><span class="thumb"></span></label></div>') +
      '<div class="scope-tags" aria-label="' + esc(title) + '会话列表">' + chips + '</div>' +
      '<div class="scope-editor-foot"><span class="scope-count" data-scope-count>' + (list.length ? '已选 ' + list.length + ' 个会话' : '未选择') + '</span>' +
        '<div class="scope-editor-actions">' +
          '<button type="button" class="scope-add-btn" data-action="open-picker" data-mode="sessions" data-target-kind="sessions" ' + baseAttrs + '><svg class="ico ico-sm" aria-hidden="true"><use href="#i-search"/></svg>选择会话</button>' +
          '<button type="button" class="scope-add-btn outline" data-action="open-picker" data-mode="sessions" data-target-kind="sessions" data-manual-focus="1" ' + baseAttrs + '><svg class="ico ico-sm" aria-hidden="true"><use href="#i-plug"/></svg>手动添加</button>' +
          (list.length ? '<button type="button" class="scope-add-btn ghost" data-action="scope-clear-list" data-kind="' + esc(kind) + '" data-feature="' + esc(feat) + '" data-side="' + esc(side || '') + '">清空</button>' : '') +
        '</div></div></div>';
  }
  function updateScopeEditorDom(kind, feat = '', side = '') {
    if (!store.settingsForm) return;
    const root = document.querySelector('.scope-editor[data-kind="' + CSS.escape(kind) + '"][data-feature="' + CSS.escape(feat) + '"][data-side="' + CSS.escape(side || '') + '"]');
    if (!root) return;
    const tmp = document.createElement('div'); tmp.innerHTML = scopeEditorHtml(kind, feat, side);
    const next = tmp.firstElementChild;
    root.replaceWith(next);
    if (feat) {
      const row = document.querySelector('.scope-row[data-scope="' + CSS.escape(feat) + '"]');
      if (row) {
        const v = store.settingsForm.channels[feat] || { white: '', black: '' };
        const count = uniq(splitList(v.white).concat(splitList(v.black))).length;
        const sm = row.querySelector('summary small'); if (sm) sm.textContent = count ? '限制 ' + count + ' 个会话' : '不限';
        row.dataset.restricted = count ? '1' : '0';
      }
    }
    syncSettingsSave();
    applyScopeFilter();
  }
  function applyScopeFilter() {
    if (store.tab !== 'settings' || store.settingsTab !== 'scopes') return;
    const q = $('#scope-search') ? $('#scope-search').value : '';
    const terms = proTerms(q);
    const quick = store.scopeQuick || 'all';
    let matched = false;
    document.querySelectorAll('.scope-row').forEach((row) => {
      const name = row.querySelector('b') ? row.querySelector('b').textContent : '';
      const textOk = proMatchTerms(row.dataset.scope + ' ' + name, terms);
      const restricted = row.dataset.restricted === '1';
      const quickOk = quick === 'all' || (quick === 'restricted' && restricted) || (quick === 'open' && !restricted);
      row.hidden = !(textOk && quickOk);
      if (!row.hidden) matched = true;
    });
    const empty = $('#scope-empty'); if (empty) { empty.hidden = matched || !document.querySelector('.scope-row'); empty.textContent = quick === 'restricted' ? '没有已设置范围的功能' : quick === 'open' ? '没有未限制的功能' : '没有找到这个功能'; }
  }
  const PREFIX_SUGGESTIONS = ['!', '/', '！', '？', '#', '.'];
  function prefixSetError(message) {
    const err = $('#prefix-error');
    if (err) { err.textContent = message || ''; err.hidden = !message; }
    const pin = $('[data-prefix-input]');
    if (pin) {
      if (message) { pin.classList.add('error'); pin.setAttribute('aria-invalid', 'true'); }
      else { pin.classList.remove('error'); pin.removeAttribute('aria-invalid'); }
    }
  }
  function renderPrefixEditor() {
    const f = store.settingsForm; if (!f) return;
    const arr = Array.isArray(f.prefixes) ? f.prefixes : [];
    const list = $('#prefix-list'), quick = $('#prefix-quick'), count = $('#prefix-count');
    const input = $('#sf-prefix-input'), addBtn = $('#prefix-add-btn');
    if (list) {
      list.innerHTML = arr.length ? arr.map((p, i) =>
        '<span class="prefix-chip' + (i === 0 ? ' is-primary' : '') + '" role="listitem" data-prefix-chip="' + esc(p) + '">' +
          '<span class="prefix-glyph">' + esc(p) + '</span>' +
          (i === 0 ? '<span class="prefix-role">主前缀</span>' : '<button type="button" class="prefix-make" data-action="prefix-primary" data-prefix="' + esc(p) + '" aria-label="将 ' + esc(p) + ' 设为主前缀" title="设为主前缀">设为主</button>') +
          '<button type="button" class="prefix-remove" data-action="prefix-remove" data-prefix="' + esc(p) + '" aria-label="删除前缀 ' + esc(p) + '" title="删除前缀"><svg class="ico ico-sm" aria-hidden="true"><use href="#i-close"/></svg></button>' +
        '</span>'
      ).join('') : '<div class="prefix-empty">至少保留一个指令前缀</div>';
    }
    if (count) count.textContent = arr.length + ' / 8';
    if (quick) {
      const missing = PREFIX_SUGGESTIONS.filter((x) => !arr.includes(x));
      quick.innerHTML = arr.length >= 8 || !missing.length ? '' :
        '<span class="prefix-quick-label">顺手添加</span>' + missing.slice(0, 4).map((x) =>
          '<button type="button" class="prefix-suggest" data-action="prefix-add-one" data-prefix="' + esc(x) + '">+ ' + esc(x) + '</button>').join('');
    }
    if (input) {
      input.disabled = arr.length >= 8;
      input.placeholder = arr.length >= 8 ? '已达到 8 个前缀上限，可先删除一个' : '输入新前缀，如 ! 或 /';
    }
    if (addBtn) addBtn.disabled = arr.length >= 8;
  }
  function prefixAdd(raw) {
    const f = store.settingsForm; if (!f) return;
    const arr = Array.isArray(f.prefixes) ? f.prefixes : (f.prefixes = []);
    const tokens = String(raw == null ? '' : raw).split(/[\s,，]+/u).map((x) => x.trim()).filter(Boolean);
    if (!tokens.length) { prefixSetError('输入一个前缀，例如 ! 或 /'); return; }
    let added = 0, lastError = '';
    for (const token of tokens) {
      if ([...token].length > 8) { lastError = '每个前缀最多 8 个字符'; continue; }
      if (arr.includes(token)) { lastError = '前缀「' + token + '」已经在列表里'; continue; }
      if (arr.length >= 8) { lastError = '最多保留 8 个前缀'; break; }
      arr.push(token); added += 1;
    }
    if (added) {
      const input = $('#sf-prefix-input');
      if (input) { input.value = ''; }
      prefixSetError('');
      renderPrefixEditor();
      syncSettingsSave();
      const pin = $('#sf-prefix-input');
      if (pin && !pin.disabled) { try { pin.focus({ preventScroll: true }); } catch {} }
    }
    if (lastError) prefixSetError(lastError);
  }
  function prefixRemove(value) {
    const f = store.settingsForm; if (!f) return;
    const arr = Array.isArray(f.prefixes) ? f.prefixes : [];
    if (arr.length <= 1) { prefixSetError('至少保留一个指令前缀，先添加新前缀再删除。'); return; }
    const idx = arr.indexOf(value);
    if (idx < 0) return;
    arr.splice(idx, 1);
    prefixSetError('');
    renderPrefixEditor();
    syncSettingsSave();
  }
  function prefixMakePrimary(value) {
    const f = store.settingsForm; if (!f) return;
    const arr = Array.isArray(f.prefixes) ? f.prefixes : [];
    const idx = arr.indexOf(value);
    if (idx <= 0) return;
    arr.splice(idx, 1); arr.unshift(value);
    prefixSetError('');
    renderPrefixEditor();
    syncSettingsSave();
  }
  document.addEventListener('keydown', (e) => {
    if (!e.target?.matches?.('[data-prefix-input]') || e.key !== 'Enter') return;
    e.preventDefault();
    prefixAdd(e.target.value);
  });
  const SETTINGS_TAB_IDS = ['general', 'connections', 'scopes', 'system'];
  const SETTINGS_TAB_LABELS = { general: '日常', connections: '账号', scopes: '范围', system: '维护' };
  function setSettingsTab(tab, opts = {}) {
    if (!SETTINGS_TAB_IDS.includes(tab)) return false;
    const prev = store.settingsTab || 'general';
    if (prev === tab && !opts.force) return true;
    store.settingsTab = tab;
    render(true);
    if (opts.direction) {
      const body = document.getElementById('settings-body');
      if (body) {
        body.classList.remove('settings-subtab-in');
        body.dataset.subdir = opts.direction;
        void body.offsetWidth;
        body.classList.add('settings-subtab-in');
      }
    }
    if (opts.scroll !== false) window.scrollTo(0, 0);
    return true;
  }
  function renderSettings() {
    if (!store.settings || !store.settingsForm) {
      return '<div class="page"><div class="card"><div class="switch-row"><div><div class="label">系统设置</div><div class="hint">' + (store.settingsError ? esc(store.settingsError) : '正在读取宿主设置…') + '</div></div><button class="mini-btn" data-action="settings-refresh">重试</button></div></div></div>';
    }
    const f = store.settingsForm, s = store.settings.settings || {};
    const tab = store.settingsTab || 'general';
    const tabs = [['general', '日常'], ['connections', '账号'], ['scopes', '范围'], ['system', '维护']];
    let body = '';
    if (tab === 'general') {
      const theme = themePreference();
      const font = localStorage.getItem('acumen_font') || 'standard';
      body = '<div class="settings-columns"><div class="card settings-card">' +
        '<div class="prefix-title-row"><h3>指令前缀</h3><span class="prefix-count" id="prefix-count">' + f.prefixes.length + ' / 8</span></div>' +
        '<div class="form-row prefix-manager" data-prefix-manager>' +
        '<div class="prefix-list" id="prefix-list" role="list" aria-label="已配置的指令前缀"></div>' +
        '<div class="prefix-add-row"><input class="input" id="sf-prefix-input" data-prefix-input type="text" maxlength="8" placeholder="输入新前缀，如 ! 或 /" autocomplete="off" enterkeyhint="done" aria-describedby="prefix-help"><button type="button" class="tonal-btn primary" data-action="prefix-add" id="prefix-add-btn">添加</button></div>' +
        '<div class="prefix-quick" id="prefix-quick"></div>' +
        '<div class="field-error" id="prefix-error" role="alert" hidden></div>' +
        '<div class="hint-inline" id="prefix-help">聊天里以这些符号开头触发机器人指令；第一个是主前缀，用于帮助和指令示例。点 × 删除，点「设为主」调整主前缀；最多 8 个，每个最多 8 个字符。</div></div></div>' +
        '<div class="card settings-card"><h3>外观与主题</h3>' +
        '<button type="button" class="appearance-card" data-action="go-appearance">' +
          '<span class="tile-large" aria-hidden="true"><svg class="ico" aria-hidden="true"><use href="#i-palette"/></svg></span>' +
          '<span class="appearance-copy"><strong>主题、强调色与阅读习惯</strong><span>' + esc(appearance.summary()) + ' · 行距 ' + esc((READING_LINES.find((x) => x[0] === appearance.reading().line) || ['', '标准'])[1]) + '</span></span>' +
          '<span class="appearance-swatches" aria-hidden="true"><i></i><i></i><i></i></span>' +
          '<span class="appearance-action">自定义<svg class="ico" aria-hidden="true"><use href="#i-next"/></svg></span>' +
        '</button></div></div>' +
        '<div class="card settings-card"><div class="switch-row"><div><h3>自动更新</h3><div class="hint">在维护时段更新知微和插件。核心更新会重启，锁定版本的插件将跳过。</div></div><label class="switch"><input type="checkbox" data-sf-check="update.auto" ' + (f.update.auto ? 'checked' : '') + ' aria-label="自动更新"><span class="track"></span><span class="thumb"></span></label></div>' +
        '<details class="adv-details settings-adv"><summary>高级设置 · 更新源、时间与控制台</summary><div class="adv-body">' +
        '<div class="section-head" style="margin:4px 0 0"><h2>更新源与时间</h2></div>' +
        '<div class="form-row"><label for="sf-repos">更新源地址</label><textarea class="input" id="sf-repos" rows="3" data-sf="update.repositories" placeholder="每行一个 https:// 地址">' + esc(f.update.repositories) + '</textarea><div class="hint-inline">每行一个地址，清空后无法在线安装和更新</div></div>' +
        '<div class="form-grid"><div class="form-row"><label for="sf-chan">更新通道</label><input class="input" id="sf-chan" data-sf="update.channel" value="' + esc(f.update.channel) + '" placeholder="stable"></div>' +
        '<div class="form-row"><label for="sf-ws">维护窗口开始</label><input class="input" id="sf-ws" data-sf="update.window_start" value="' + esc(f.update.window_start) + '" placeholder="03:00"></div>' +
        '<div class="form-row"><label for="sf-we">维护窗口结束</label><input class="input" id="sf-we" data-sf="update.window_end" value="' + esc(f.update.window_end) + '" placeholder="05:00"></div>' +
        '<div class="form-row"><label for="sf-jitter">检查抖动（秒）</label><input class="input" id="sf-jitter" type="number" min="0" max="86400" data-sf="update.jitter_seconds" value="' + esc(f.update.jitter_seconds) + '"></div>' +
        '<div class="form-row"><label for="sf-interval">检查间隔（分钟）</label><input class="input" id="sf-interval" type="number" min="5" max="10080" data-sf="update.check_interval_minutes" value="' + esc(f.update.check_interval_minutes) + '"></div></div>' +
        '<div class="section-head" style="margin:8px 0 0"><h2>控制台监听</h2></div>' +
        '<div class="form-grid"><div class="form-row"><label for="sf-cbind">绑定地址</label><input class="input" id="sf-cbind" data-sf="console.bind" value="' + esc(f.console.bind) + '" placeholder="127.0.0.1"></div>' +
        '<div class="form-row"><label for="sf-cport">端口</label><input class="input" id="sf-cport" type="number" min="1" max="65535" data-sf="console.port" value="' + esc(f.console.port) + '"></div>' +
        '<div class="form-row"><label for="sf-cdev">开发资源目录（可选）</label><input class="input" id="sf-cdev" data-sf="console.dev_assets" value="' + esc(f.console.dev_assets) + '" placeholder="留空使用已验签的控制台资源"></div></div>' +
        '<div class="switch-row"><div><div class="label">启用控制台</div><div class="hint">访问口令 ' + (s.console && s.console.token_set ? '已设置（不回显）' : '未设置') + '。绑定地址、端口与开关改动需重启宿主后生效；其余设置保存后立即生效</div></div><label class="switch"><input type="checkbox" data-sf-check="console.enabled" ' + (f.console.enabled ? 'checked' : '') + ' aria-label="启用控制台"><span class="track"></span><span class="thumb"></span></label></div>' +
        '</div></details></div>';
    } else if (tab === 'scopes') {
      const sorted = Object.keys(f.channels).sort((a, b) => featureDisplayName(a).localeCompare(featureDisplayName(b), 'zh'));
      const restrictedCount = sorted.filter((feat) => { const v = f.channels[feat]; return uniq(splitList(v.white).concat(splitList(v.black))).length > 0; }).length;
      const quick = store.scopeQuick || 'all';
      body = '<div class="section-head"><h2>全局消息过滤</h2><span>黑名单与白名单互斥</span></div>' +
        '<p class="settings-note">点击列表里的 × 可移除；「选择会话」从 QQ / 微信目录多选，「手动添加」可指定适配器后输入群号或会话 ID。</p>' +
        '<div class="settings-columns">' + scopeEditorHtml('blacklist') + scopeEditorHtml('whitelist') + '</div>' +
        (sorted.length ? '<div id="scope-features" class="section-head"><h2>功能生效范围</h2><span>' + sorted.length + ' 项</span></div>' +
        '<p class="settings-note">给单个功能设置白名单或黑名单；白名单留空表示全部会话，黑名单优先。展开某一项即可编辑。</p>' +
        '<div class="scope-toolbar">' +
          (sorted.length > 5 ? '<label class="scope-search-wrap"><svg class="ico ico-sm" aria-hidden="true"><use href="#i-search"/></svg><input id="scope-search" class="input" type="search" aria-label="查找功能" placeholder="按名称查找功能" autocomplete="off"></label>' : '') +
          '<div class="scope-quick" role="group" aria-label="按范围状态筛选">' +
            '<button type="button" class="scope-quick-btn' + (quick === 'all' ? ' active' : '') + '" data-action="scope-quick" data-quick="all" aria-pressed="' + (quick === 'all') + '">全部 ' + sorted.length + '</button>' +
            '<button type="button" class="scope-quick-btn' + (quick === 'restricted' ? ' active' : '') + '" data-action="scope-quick" data-quick="restricted" aria-pressed="' + (quick === 'restricted') + '">已限制 ' + restrictedCount + '</button>' +
            '<button type="button" class="scope-quick-btn' + (quick === 'open' ? ' active' : '') + '" data-action="scope-quick" data-quick="open" aria-pressed="' + (quick === 'open') + '">不限 ' + (sorted.length - restrictedCount) + '</button>' +
          '</div></div>' +
        '<div class="scope-list">' + sorted.map((feat) => {
          const name = featureDisplayName(feat);
          const v = f.channels[feat];
          const count = uniq(splitList(v.white).concat(splitList(v.black))).length;
          return '<details class="adv-details scope-row" data-scope="' + esc(feat) + '" data-restricted="' + (count ? '1' : '0') + '"' + dkeyAttr('scope:' + feat) + '><summary><span class="scope-row-title"><b>' + esc(name) + '</b><small>' + (count ? '限制 ' + count + ' 个会话' : '不限') + '</small></span></summary><div class="adv-body">' +
            '<div class="channel-cols">' + scopeEditorHtml('', feat, 'white') + scopeEditorHtml('', feat, 'black') + '</div>' +
            '<div class="scope-row-foot"><button class="mini-btn" data-action="clear-channel" data-feature="' + esc(feat) + '">清空范围</button></div></div></details>';
        }).join('') + '<div class="empty compact" id="scope-empty" hidden>没有找到这个功能</div></div>' : '');
    } else if (tab === 'connections') {
      body = renderAccounts(f, s);
    } else {
      const doc = store.doctor || {};
      const report = (doc.report || (store.data && store.data.doctor) || {});
      const paths = s.paths || {};
      const tools = report.tools || {};
      const errs = (store.data && store.data.worker_errors) || [];
      const hubLinks = [
        ['updates', '更新与版本', '检查页面、核心与功能更新', 'update'],
        ['recovery', '运行状态与消息送达', '连接、故障、回执与诊断', 'pulse'],
        ['logs', '实时日志', '消息事件与系统运行日志', 'terminal'],
        ['config', '全部插件配置', '集中调整所有功能的配置项', 'plug'],
        ['audit', '审计记录', '查看操作历史与变更', 'history'],
        ['backups', '配置备份', '备份、查看差异与恢复', 'archive'],
        ['migrate', '迁移与核验', '从旧实例导入并核验数据', 'swap'],
      ];
      const hubHtml = '<div class="section-head"><h2>工具与记录</h2><span>' + (hubLinks.length + 1) + ' 个入口</span></div>' +
        '<div class="settings-hub" role="navigation" aria-label="工具与记录">' +
          hubLinks.map(([to, label, hint, icon]) => '<button type="button" class="hub-tile" data-action="jump" data-to="' + to + '">' +
            '<span class="hub-tile-icon" aria-hidden="true"><svg class="ico" aria-hidden="true"><use href="#i-' + icon + '"/></svg></span>' +
            '<span class="hub-tile-copy"><b>' + esc(label) + '</b><small>' + esc(hint) + '</small></span>' +
            '<svg class="ico hub-tile-next" aria-hidden="true"><use href="#i-next"/></svg></button>').join('') +
          '<button type="button" class="hub-tile" data-action="pick-package">' +
            '<span class="hub-tile-icon" aria-hidden="true"><svg class="ico" aria-hidden="true"><use href="#i-archive"/></svg></span>' +
            '<span class="hub-tile-copy"><b>安装本地插件包</b><small>选择 .apkg 文件离线安装</small></span>' +
            '<svg class="ico hub-tile-next" aria-hidden="true"><use href="#i-next"/></svg></button>' +
        '</div>';
      body = hubHtml + '<div class="section-head"><h2>宿主与路径</h2><span>本机实例</span></div><div class="card"><div class="switch-row"><div><div class="label">诊断与版本</div><div class="hint">版本 v' + esc((store.data && store.data.host.version) || '?') + ' · PID ' + esc((store.data && store.data.host.pid) || '?') + '</div></div><button class="mini-btn" data-action="doctor-refresh">刷新诊断</button></div>' +
        '<div class="info-grid"><div class="info-tile"><b>实例根</b><span>' + esc(paths.root || '') + '</span></div><div class="info-tile"><b>配置文件</b><span>' + esc(paths.config || '') + '</span></div><div class="info-tile"><b>数据目录</b><span>' + esc(paths.data || '') + '</span></div><div class="info-tile"><b>日志目录</b><span>' + esc(paths.logs || '') + '</span></div><div class="info-tile"><b>备份目录</b><span>' + esc(paths.backups || '') + '</span></div><div class="info-tile"><b>平台</b><span>' + esc((report.platform && (report.platform.os + ' ' + report.platform.arch + ' · 页 ' + report.platform.page_size)) || '见诊断') + '</span></div></div></div>' +
        '<div class="section-head"><h2>外部工具</h2><span>' + Object.keys(tools).length + ' 项</span></div><div class="card"><div class="card-meta">' + (Object.keys(tools).length ? Object.entries(tools).map(([name, t]) => '<span class="chip ' + (t && t.present ? 'ok' : 'warn') + '">' + esc(name) + (t && t.version ? ' ' + esc(String(t.version).split(' ')[0]) : (t && t.present ? '' : ' 缺失')) + '</span>').join('') : '<span class="chip outline">点击「刷新诊断」读取 ffmpeg / chromium / yt-dlp 等工具</span>') + '</div></div>' +
        (errs.length ? '<div class="notice err" style="margin-top:10px">存在 ' + errs.length + ' 项 worker 故障：' + esc(errs.map((e) => e.feature + '×' + e.failures).join('、')) + '</div>' : '') +
        '<div class="section-head"><h2>诊断缓存</h2><span>释放临时数据</span></div><div class="card"><div class="card-actions">' +
          '<button class="mini-btn" data-action="cache-clear">清理诊断缓存</button>' +
          '<button class="mini-btn" data-action="refresh-state">刷新宿主状态</button></div>' +
          '<p class="hint-inline" style="margin:10px 0 0">常驻由 runit 与系统看守负责。配置外部启停命令后可在下方直接重启或停止；未配置时请使用 acumen restart / acumen stop。</p></div>' +
        '<div class="section-head"><h2>服务启停</h2><span>' + (((store.data && store.data.power && (store.data.power.restart_configured || store.data.power.stop_configured))) ? '已配置' : '仅命令行') + '</span></div>' +
        '<div class="card"><div class="hint-inline">执行前需输入确认文本；重启由外部服务拉起，停止后需在 Termux 执行 acumen start。</div>' +
        ((store.data && store.data.power && (store.data.power.restart_configured || store.data.power.stop_configured)) ? '<div class="card-actions" style="margin-top:10px">' + (store.data.power.restart_configured ? '<button class="mini-btn" data-action="power-ask" data-power="restart">重启服务</button>' : '') + (store.data.power.stop_configured ? '<button class="mini-btn danger" data-action="power-ask" data-power="stop">停止服务</button>' : '') + '</div>' : '<div class="notice">未配置 ACUMEN_POWER_RESTART_CMD / ACUMEN_POWER_STOP_CMD；请使用命令行 acumen restart / acumen stop。</div>') +
        (store.powerConfirm ? '<div class="confirm-box"><div class="label">确认' + (store.powerConfirm === 'stop' ? '停止' : '重启') + '知微</div><p class="card-sub">请输入确认文本「<code>' + (store.powerConfirm === 'stop' ? '停止知微' : '重启知微') + '</code>」后继续。</p><input class="input" id="power-confirm" autocomplete="off" placeholder="' + (store.powerConfirm === 'stop' ? '停止知微' : '重启知微') + '"><div class="card-actions"><button class="tonal-btn danger" data-action="power-confirm" data-power="' + store.powerConfirm + '">确认执行</button><button class="tonal-btn outline" data-action="power-cancel">取消</button></div></div>' : '') + '</div>';
    }
    queueMicrotask(() => {
      if (store.tab !== 'settings') return;
      syncSettingsSave();
      if (tab === 'general') renderPrefixEditor();
      // 只恢复本次编辑输入的令牌。不要把它放进布局字符串、日志或浏览器存储。
      if (tab === 'connections') f.bots.forEach((b, idx) => {
        const field = $('#bot-token-' + idx); if (field && b.token) field.value = b.token;
      });
      if (tab === 'scopes') { applyScopeFilter(); loadScopeDirectory(); }
    });
    return '<div class="page settings-page"><div class="settings-heading"><h2>系统设置</h2><button class="icon-btn" data-action="settings-refresh" aria-label="重新读取设置" title="重新读取设置"><svg class="ico" aria-hidden="true"><use href="#i-refresh"/></svg></button></div>' +
      (store.settingsError ? '<div class="notice err">' + esc(store.settingsError) + '</div>' : '') +
      '<nav class="settings-tabs" role="tablist" aria-label="设置分区">' + tabs.map(([id, label]) => '<button type="button" class="settings-tab" role="tab" id="stab-' + id + '" tabindex="' + (tab === id ? 0 : -1) + '" aria-selected="' + (tab === id) + '" aria-controls="settings-body" data-action="settings-tab" data-stab="' + id + '">' + label + '</button>').join('') + '</nav>' +
      '<div id="settings-body" role="tabpanel" aria-labelledby="stab-' + tab + '">' + body + '</div>' +
      '<div id="settings-save" hidden><span id="settings-dirty" role="status" hidden>尚未保存</span><button class="tonal-btn outline" data-action="reset-settings-form">撤销修改</button><button class="tonal-btn primary" data-action="save-settings">保存设置</button></div></div>';
  }
  document.addEventListener('keydown', (e) => {
    if (!e.target?.matches?.('[data-stab]') || !['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key)) return;
    const tabs = [...document.querySelectorAll('[data-stab]')];
    const next = e.key === 'Home' ? 0 : e.key === 'End' ? tabs.length - 1 : (tabs.indexOf(e.target) + (e.key === 'ArrowRight' ? 1 : -1) + tabs.length) % tabs.length;
    e.preventDefault();
    const nextId = tabs[next]?.dataset.stab || '';
    tabs[next]?.click();
    if (nextId) requestAnimationFrame(() => document.getElementById('stab-' + nextId)?.focus({ preventScroll: true }));
  });
  function pluginConfigPanel(pkg) {
    return ((pkg && pkg.panels) || []).find((p) => p && p.manages_config) || null;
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
      { key: 'all', label: '全部' },
      { key: 'errors', label: '需要处理' },
      { key: 'configurable', label: '可调整' },
      { key: 'disabled', label: '已停用' },
      { key: 'panels', label: '有面板' },
    ];
    const { section, quick } = pluginFilterState('config');
    const activeQuick = quickTests[quick] ? quick : 'all';
    const list = pluginListSort('config', all.filter((p) => {
      if (section !== 'all' && pluginSection(p) !== section) return false;
      if (!quickTests[activeQuick](p)) return false;
      const hay = pluginSearchText(p) + ' ' + sectionLabel(pluginSection(p)) + ' ' + (p.config_schema || []).map((c) => c.key + ' ' + (c.label || '') + ' ' + (c.description || '')).join(' ');
      return matchesText(hay, store.query);
    }));
    const totalFields = all.reduce((n, p) => n + (pluginConfigPanel(p) ? 0 : (p.config_schema || []).length), 0);
    const cards = list.map((p) => {
      const cfgPanel = pluginConfigPanel(p);
      const featureCount = (p.features || []).length;
      const feats = (p.features || []).map((f) => (!f.enabled ? '<span class="chip outline">' + esc(featureCount > 1 ? f.id + ' · ' : '') + '已停用</span>' : '') + ((f.config_errors || []).length ? '<span class="chip err">配置错误 ' + f.config_errors.length + '</span>' : '')).join('');
      const countChip = cfgPanel ? '<span class="chip">面板内配置</span>' : ((p.config_schema || []).length ? '<span class="chip">' + p.config_schema.length + ' 项配置</span>' : '<span class="chip outline">无配置项</span>');
      return '<article class="card cfg-index-card"><div class="card-row">' + monogram(p.display_name, p.id) +
        '<div class="card-main"><div class="cfg-index-copy"><h3 class="card-title">' + esc(p.display_name) + '<span class="chip outline">v' + esc(p.version) + '</span></h3>' +
        '<div class="card-meta">' + countChip + '<span class="chip section-chip">' + esc(sectionLabel(pluginSection(p))) + '</span>' + feats + '</div></div>' +
        (pluginHasErrors(p) ? '<p class="task-error">' + esc((p.features || []).flatMap((f) => f.config_errors || []).join('; ')) + '</p>' : '') +
        '<div class="card-actions">' + (cfgPanel
          ? '<button class="mini-btn primary" data-action="open-panel" data-id="' + esc(p.id) + '" data-panel="' + esc(cfgPanel.id) + '">打开' + esc(cfgPanel.title || '专用面板') + '</button>'
          : '<button class="mini-btn primary" data-action="open-plugin-config" data-id="' + esc(p.id) + '">调整设置</button>') +
        ((p.panels || []).length ? '<button class="mini-btn outline" data-action="open-plugin" data-id="' + esc(p.id) + '">详情与面板</button>' : '') + '</div></div></div></article>';
    }).join('');
    return '<div class="page config-index-page"><header class="page-head"><div class="page-head-text"><h1 class="page-title" tabindex="-1">全部插件配置</h1><p class="page-sub">' + all.length + ' 个功能 · ' + totalFields + ' 项设置；常用项直接调，高级项已折叠；保存自动备份并立即生效。</p></div><div class="page-actions"><button class="mini-btn" data-action="go-backups">配置备份</button><button class="mini-btn" data-action="go-settings">系统设置</button></div></header>' +
      filterBarHtml('config', all.length, sectionCountsFor(all, pluginSection), quickDefs, list.length,
        [['default', '默认排序'], ['name', '按名称'], ['fields', '配置项多优先']]) +
      '<div class="grid">' + (cards || '<div class="empty"><strong>没有匹配的插件</strong>调整分类或快捷筛选，或清除筛选查看全部 ' + all.length + ' 个插件。</div>') + '</div></div>';
  }
  /* ==================== 外观与主题页 ==================== */
  function appearanceSwatch(hex, label, checked, engine) {
    const s = engine ? engine.sample(hex, 'tonal') : { primary: hex, secondary: '#e4e6e9', tertiary: '#8e8a83' };
    return '<label class="swatch" style="--_seed:' + hex + ';--_a:' + s.primary + ';--_b:' + s.secondary + ';--_c:' + s.tertiary + '">' +
      '<input type="radio" name="seed" value="' + hex + '"' + (checked ? ' checked' : '') + '>' +
      '<span class="swatch-disc" aria-hidden="true"><svg class="ico" aria-hidden="true"><use href="#i-check"/></svg></span>' +
      '<span class="swatch-label">' + esc(label) + '</span></label>';
  }
  function renderAppearance() {
    const prefs = appearance.prefs();
    const scale = appearance.scale();
    const reading = appearance.reading();
    const engine = appearance.engine;
    if (!engine) {
      appearance.load().then(() => { if (store.tab === 'appearance') render(true); }).catch((e) => toast(e.message || String(e), true));
    }
    const presets = THEME_SEEDS.map(([hex]) => hex);
    const picked = appearance.picked.filter((hex) => !presets.includes(hex));
    const custom = !presets.includes(prefs.seed) && !picked.includes(prefs.seed);
    const radio = (name, value, checked, label, icon) =>
      '<label class="segment"><input type="radio" name="' + name + '" value="' + value + '" data-appa="' + name + '"' + (checked ? ' checked' : '') + '>' + (icon ? (icon === 'auto' ? '<svg class="ico" aria-hidden="true"><use href="#i-contrast"/></svg>' : '<svg class="ico" aria-hidden="true"><use href="#i-' + icon + '"/></svg>') : '') + esc(label) + '</label>';
    const seedSwatches = THEME_SEEDS.map(([hex, label]) => appearanceSwatch(hex, label, hex === prefs.seed, engine)).join('') +
      picked.map((hex, i) => appearanceSwatch(hex, '图中 ' + (i + 1), hex === prefs.seed, engine)).join('') +
      (custom ? appearanceSwatch(prefs.seed, '自选', true, engine).replace('name="seed" value="', 'name="seed" data-custom="1" value="') : '');
    const paperCards = PAPER_TONES.map(([id, label, hint]) =>
      '<label class="paper-card" data-paper="' + id + '">' +
        '<input type="radio" name="paper" value="' + id + '"' + (id === prefs.paper ? ' checked' : '') + '>' +
        '<span class="paper-sheet" aria-hidden="true"><i></i><i></i><i></i></span>' +
        '<span class="paper-name">' + esc(label) + '</span><span class="paper-hint">' + esc(hint) + '</span>' +
        '<span class="variant-check" aria-hidden="true"><svg class="ico" aria-hidden="true"><use href="#i-check"/></svg></span>' +
      '</label>').join('');
    const variantCards = THEME_VARIANTS.map(([id, label, hint]) => {
      const sample = engine ? engine.sample(prefs.seed, id) : { primary: prefs.seed, secondary: 'var(--md-sys-color-secondary-container)', tertiary: 'var(--md-sys-color-tertiary)' };
      return '<label class="variant" data-variant-sample="' + id + '" style="--_a:' + sample.primary + ';--_b:' + sample.secondary + ';--_c:' + sample.tertiary + '">' +
        '<input type="radio" name="variant" value="' + id + '" data-appa="variant"' + (id === prefs.variant ? ' checked' : '') + ' aria-describedby="variant-' + id + '-hint">' +
        '<span class="variant-strip" aria-hidden="true"><i></i><i></i><i></i></span>' +
        '<span class="variant-text"><span class="variant-name">' + esc(label) + '</span><span class="variant-hint" id="variant-' + id + '-hint">' + esc(hint) + '</span></span>' +
        '<span class="variant-check" aria-hidden="true"><svg class="ico" aria-hidden="true"><use href="#i-check"/></svg></span></label>';
    }).join('');
    return '<div class="page appearance-page" id="appearance">' +
      '<header class="page-head"><div class="page-head-text">' +
        '<button type="button" class="appearance-back" data-action="go-settings"><svg class="ico" aria-hidden="true"><use href="#i-next"/></svg>设置</button>' +
        '<h1 class="page-title" tabindex="-1">外观与主题</h1>' +
      '</div></header>' +
      '<section class="card look-preview" aria-labelledby="look-preview-title">' +
        '<div class="look-preview-head"><h2 class="look-label" id="look-preview-title">实时预览</h2><span class="look-tag" id="appearance-summary">' + esc(appearance.summary()) + '</span></div>' +
        '<div class="look-sheet" aria-hidden="true"><div class="look-sheet-main"><span class="look-kicker">运行中</span><b class="look-value">3 天 4 小时</b><p class="look-copy">把复杂留给系统，把清爽留给你。</p></div><span class="look-dot"></span></div>' +
        '<div class="look-row" aria-hidden="true"><span class="task-icon tone-ai"><svg class="ico" aria-hidden="true"><use href="#i-palette"/></svg></span><span class="look-lines"><b>前景与表面</b><span>正文 ' + Math.round(14 * scale) + 'px · 行距 ' + esc((READING_LINES.find((x) => x[0] === reading.line) || READING_LINES[1])[2]) + ' · WCAG 2.2 AA</span></span><span class="look-switch"></span></div>' +
        '<div class="look-actions" aria-hidden="true"><span class="btn-filled">主要</span><span class="btn-tonal">次要</span><span class="status">已选</span><span class="status status-success">成功</span><span class="status status-warning">提醒</span></div>' +
      '</section>' +
      '<section class="appearance-section" aria-labelledby="paper-title">' +
        '<div class="appearance-section-head"><h2 class="appearance-section-title" id="paper-title">基底色板</h2><span class="appearance-section-meta">Neutral / Stone / Slate · 明暗自动适配</span></div>' +
        '<fieldset class="paper-grid" aria-labelledby="paper-title">' + paperCards + '</fieldset>' +
      '</section>' +
      '<section class="appearance-section" aria-labelledby="variant-title">' +
        '<div class="appearance-section-head"><h2 class="appearance-section-title" id="variant-title">强调风格</h2><span class="appearance-section-meta">同一颗强调色，三种饱和程度</span></div>' +
        '<fieldset class="variants" aria-labelledby="variant-title">' + variantCards + '</fieldset>' +
      '</section>' +
      '<section class="appearance-section" aria-labelledby="seed-title">' +
        '<div class="appearance-section-head"><h2 class="appearance-section-title" id="seed-title">强调色</h2><span class="appearance-section-meta">只用在主操作、链接与选中状态，不染基底</span></div>' +
        '<fieldset class="swatches" aria-labelledby="seed-title">' + seedSwatches + '</fieldset>' +
      '</section>' +
      '<section class="appearance-section" aria-labelledby="look-title">' +
        '<div class="appearance-section-head"><h2 class="appearance-section-title" id="look-title">阅读与明暗</h2><span class="appearance-section-meta">密度与字号只影响这台设备</span></div>' +
        '<div class="appearance-settings">' +
          '<div class="appearance-setting"><div class="appearance-setting-label"><b id="mode-title">明暗</b><span>浅色、深色或跟随系统</span></div><fieldset class="segmented" aria-labelledby="mode-title">' + THEME_MODES.map(([id, label, icon]) => radio('mode', id, id === prefs.mode, label, icon)).join('') + '</fieldset></div>' +
          '<div class="appearance-setting"><div class="appearance-setting-label"><b id="scale-title">字号</b><span>整页按比例放大，排版不挤</span></div><fieldset class="segmented" aria-labelledby="scale-title">' + SCALES.map(([value, label]) => '<label class="segment"><input type="radio" name="scale" value="' + value + '" data-appa="scale"' + (Math.abs(value - scale) < 0.0001 ? ' checked' : '') + '>' + esc(label) + '</label>').join('') + '</fieldset></div>' +
        '</div>' +
      '</section>' +
      '<details class="adv-details appearance-more"' + dkeyAttr('appearance:more', store.appearanceMoreOpen) + '><summary><span>更多自定义 · 对比度、行距、版心与自选色</span></summary><div class="adv-body">' +
        '<div class="appearance-settings appearance-settings-plain">' +
          '<div class="appearance-setting"><div class="appearance-setting-label"><b id="contrast-title">对比度</b><span>跟随系统时，打开系统增强对比度会自动加强</span></div><fieldset class="segmented" aria-labelledby="contrast-title">' + THEME_CONTRASTS.map(([id, label]) => radio('contrast', id, prefs.contrast === id, label)).join('') + '</fieldset></div>' +
          '<div class="appearance-setting"><div class="appearance-setting-label"><b id="line-title">行距</b><span>正文与列表的呼吸感</span></div><fieldset class="segmented" aria-labelledby="line-title">' + READING_LINES.map(([id, label]) => radio('reading-line', id, id === reading.line, label, 'line-height')).join('') + '</fieldset></div>' +
          '<div class="appearance-setting"><div class="appearance-setting-label"><b id="width-title">版心宽度</b><span>宽屏上每行放多少字</span></div><fieldset class="segmented" aria-labelledby="width-title">' + READING_WIDTHS.map(([id, label]) => radio('reading-width', id, id === reading.width, label, 'width')).join('') + '</fieldset></div>' +
        '</div>' +
        '<div class="appearance-custom-row"><label class="appearance-color"><span>自选强调色</span><input type="color" name="seed-custom" id="seed-custom" value="' + esc(prefs.seed) + '" aria-label="自选强调色"><span class="num" id="seed-custom-hex">' + (custom ? esc(prefs.seed.toUpperCase()) : '') + '</span></label>' +
          '<label class="tonal-btn outline file-btn"><svg class="ico" aria-hidden="true"><use href="#i-image"/></svg>从图片取色<input type="file" name="seed-image" accept="image/*" class="visually-hidden" aria-label="从图片取色"></label>' +
          '<button type="button" class="tonal-btn outline" data-action="appearance-reset"><svg class="ico" aria-hidden="true"><use href="#i-refresh"/></svg>恢复默认</button></div>' +
      '</div></details>' +
    '</div>';
  }

  function filteredLogs() {
    const list = (store.logsData && store.logsData.entries) || [];
    const q = store.logQuery.trim().toLowerCase();
    return list.filter((e) => (!store.logLevel || e.level === store.logLevel) && (!store.logFile || e.file === store.logFile) && (!q || ((e.text || '') + ' ' + (e.file || '')).toLowerCase().includes(q)));
  }
  const logParseCache = new WeakMap();
  function logParsed(e) {
    if (e && typeof e === 'object') { const hit = logParseCache.get(e); if (hit) return hit; }
    const raw = String((e && e.text) || '');
    let ts = 0, text = raw;
    const m = /^(\d{10})(?:\s*(\d{10}))?\s*(.*)$/.exec(raw);
    if (m) { ts = Number(m[2] || m[1]); text = m[3] || ''; }
    let at = '';
    if (ts) { try { at = new Date(ts * 1000).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false }); } catch {} }
    let level = String((e && e.level) || 'info').toLowerCase();
    if (level === 'erro' || level === 'err') level = 'error';
    if (level === 'debg') level = 'debug';
    const parsed = { at: at || '—', level, source: String((e && e.file) || '').replace(/^plugin-/, '').replace(/\.log$/, ''), text: text || raw };
    if (e && typeof e === 'object') logParseCache.set(e, parsed);
    return parsed;
  }
  function logRowHtml(e) {
    const row = logParsed(e);
    return '<div class="log-line lv-' + esc(row.level) + '"><time class="log-time">' + esc(row.at) + '</time><span class="log-file" title="' + esc(row.source) + '">' + esc(row.source) + '</span><span class="log-msg">' + esc(row.text) + '</span></div>';
  }
  function logEntriesHtml() {
    const rows = filteredLogs();
    if (!rows.length) return '<div class="log-empty">没有匹配的日志</div>';
    return rows.slice(-800).reverse().map(logRowHtml).join('');
  }
  function logFilterKey() {
    return [store.logQuery, store.logLevel, store.logFile, ((store.logsData && store.logsData.files) || []).map((f) => f.name).join(',')].join('\u0001');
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
      store.logsData = data; store.logsError = ''; store.dataRev += 1;
      if (store.tab === 'logs') {
        if (silent && $('#log-entries')) { if (changed) updateLogView(); }
        else render(true);
      }
    } catch (e) {
      store.logsError = e.message || String(e);
      if (store.tab === 'logs') render(true);
    } finally { store.logsBusy = false; if (!silent) setBusy(-1); }
  }
  function closeLogStream() {
    if (store.logStream) { try { store.logStream.close(); } catch {} store.logStream = null; }
    const was = store.logStreamOn; store.logStreamOn = false;
    if (was) { const el = $('#log-stream-state'); if (el) el.textContent = '轮询回退'; }
  }
  function closeEventStream() {
    if (store.eventStream) { try { store.eventStream.close(); } catch {} store.eventStream = null; }
    const was = store.eventStreamOn; store.eventStreamOn = false;
    if (was) { const el = $('#event-stream-state'); if (el) el.textContent = '轮询回退'; }
  }
  const EVENT_PLAT = { red: 'QQ', qq: 'QQ', wechat: '微信', wx: '微信' };
  const eventPlatformLabel = (p) => EVENT_PLAT[String(p || '').toLowerCase()] || (String(p || '') || '其他');
  function eventsList() { return (store.eventsData && store.eventsData.events) || []; }
  function eventCategory(e) {
    const k = (e && e.kind) || 'event';
    if (k === 'message') return 'chat';
    if (k === 'outbound') return 'outbound';
    return 'event';
  }
  function eventCounts() {
    const out = { all: 0, chat: 0, event: 0, outbound: 0 };
    for (const e of eventsList()) { out.all += 1; const c = eventCategory(e); out[c] = (out[c] || 0) + 1; }
    return out;
  }
  function eventPlatformMatch(e, wanted) {
    if (!wanted) return true;
    const p = String(e.platform || '').toLowerCase();
    const list = wanted === 'qq' ? ['qq', 'red'] : wanted === 'wechat' ? ['wechat', 'wx'] : [wanted];
    return list.includes(p);
  }
  function filteredEvents() {
    const q = store.eventsQuery.trim().toLowerCase();
    const words = q ? q.split(/\s+/).filter(Boolean) : [];
    const filter = store.eventsFilter || 'all';
    const group = store.eventsGroup || '';
    const platform = store.eventsPlatform || '';
    return eventsList().filter((e) => {
      if (filter !== 'all' && eventCategory(e) !== filter) return false;
      if (group && String(e.group_id || '') !== group && String(e.channel_id || '') !== group) return false;
      if (!eventPlatformMatch(e, platform)) return false;
      if (!words.length) return true;
      const meta = e.meta ? JSON.stringify(e.meta) : '';
      const hay = [cleanEventText(e.text), e.group_name, e.group_id, e.channel_id, e.user_name, e.user_id, e.operator_name, e.operator_id, e.target_name, e.target_id, e.title, e.feature, e.topic, e.platform, meta].join(' ').toLowerCase();
      return words.every((w) => hay.includes(w));
    });
  }
  function eventGroupOptions(list) {
    const map = new Map();
    for (const e of list) {
      const gid = String(e.group_id || '');
      const cid = String(e.channel_id || '');
      const key = gid || cid;
      if (!key) continue;
      let cur = map.get(key);
      if (!cur) {
        cur = { key, name: gid ? (e.group_name || ('群 ' + gid)) : ('私聊 · ' + cid.replace(/^private:/, '')), named: !!e.group_name, count: 0 };
        map.set(key, cur);
      } else if (gid && e.group_name && !cur.named) {
        cur.name = e.group_name; cur.named = true;
      }
      cur.count += 1;
    }
    return Array.from(map.values()).sort((a, b) => b.count - a.count || a.name.localeCompare(b.name, 'zh'));
  }
  function eventConversationLabel(e) {
    const gid = String(e.group_id || '');
    if (gid) return e.group_name || ('群 ' + gid);
    const cid = String(e.channel_id || '');
    if (cid) return '私聊 · ' + cid.replace(/^private:/, '');
    return '未知会话';
  }
  function eventTime(ms) {
    const n = Number(ms || 0);
    if (!n) return '—';
    const d = new Date(n);
    if (Number.isNaN(d.getTime())) return '—';
    const now = new Date();
    const time = p2(d.getHours()) + ':' + p2(d.getMinutes()) + ':' + p2(d.getSeconds());
    const sameDay = d.getFullYear() === now.getFullYear() && d.getMonth() === now.getMonth() && d.getDate() === now.getDate();
    return sameDay ? time : (p2(d.getMonth() + 1) + '/' + p2(d.getDate()) + ' ' + time);
  }
  function humanDuration(ms) {
    const n = Number(ms || 0);
    if (!Number.isFinite(n) || n <= 0) return '';
    const sec = ms >= 1000 ? Math.round(n / 1000) : Math.round(n);
    if (sec < 60) return sec + ' 秒';
    if (sec < 3600) return (sec < 600 ? Math.round(sec / 60) : Math.floor(sec / 60)) + ' 分钟';
    if (sec < 86400) { const h = sec / 3600; return (Math.abs(h - Math.round(h)) < 0.05 ? Math.round(h) : h.toFixed(1)) + ' 小时'; }
    return (Math.round(sec / 86400 * 10) / 10) + ' 天';
  }
  function eventSegmentsHtml(e) {
    const segs = Array.isArray(e.segments) ? e.segments : [];
    const labels = {
      image: ['图片', 'image'], face: ['表情', 'face'], video: ['视频', 'play'], audio: ['语音', 'note'],
      file: ['文件', 'archive'], forward: ['合并转发', 'swap'], at: ['@提及', 'user'], quote: ['引用', 'history'],
      reply: ['回复', 'history'], card: ['卡片', 'grid'], json: ['卡片', 'grid'], link: ['链接', 'arrow'],
      markdown: ['Markdown', 'book'], button: ['按钮', 'grid'],
    };
    const counts = new Map();
    for (const raw of segs) {
      const k = String(raw || '');
      if (!k || k === 'text') continue;
      const item = labels[k] || [k, 'grid'];
      const cur = counts.get(k) || { label: item[0], icon: item[1], n: 0 };
      cur.n += 1;
      counts.set(k, cur);
    }
    if (!counts.size) return '';
    return Array.from(counts.values()).map((c) => '<span class="event-seg"><svg class="ico ico-sm" aria-hidden="true"><use href="#i-' + c.icon + '"/></svg>' + esc(c.label) + (c.n > 1 ? ' ×' + c.n : '') + '</span>').join('');
  }
  function eventSegmentsText(e) {
    const segs = Array.isArray(e.segments) ? e.segments : [];
    const labels = { image: '图片', face: '表情', video: '视频', audio: '语音', file: '文件', forward: '合并转发', at: '@提及', quote: '引用' };
    const out = [];
    for (const s of segs) { const k = String(s || ''); if (k && k !== 'text') out.push(labels[k] || k); }
    return out.length ? '[' + out.join(' / ') + ']' : '';
  }
  function eventInfo(e) {
    const topic = String(e.topic || '');
    const kind = String(e.kind || 'event');
    const meta = e.meta || {};
    const sub = String(meta.sub_type || '').toLowerCase();
    const userName = e.user_name || e.user_id || '成员';
    const targetName = e.target_name || (e.target_id && e.target_id !== e.user_id ? e.target_id : '') || userName;
    const targetId = e.target_id || '';
    const operator = e.operator_name || e.operator_id || '管理员';
    const hasOp = !!(e.operator_id && e.operator_id !== (e.target_id || e.user_id));
    const title = e.title || '';
    const duration = humanDuration(meta.duration_ms);
    const memberNote = targetId && targetName !== targetId ? '成员 ' + targetId : '';
    if (kind === 'message') return { badge: '消息', tone: 'chat', icon: 'chat' };
    if (kind === 'outbound') return { badge: '发出', tone: 'system', icon: 'send' };
    if (topic === 'message.recalled') return { badge: '撤回', tone: 'media', icon: 'history', title: userName + ' 撤回了一条消息', quote: e.text || '' };
    if (topic === 'notice.group_increase') return { badge: '入群', tone: 'chat', icon: 'user-plus', title: (hasOp ? operator + ' 邀请 ' + targetName : targetName) + ' 加入了群聊', note: memberNote };
    if (topic === 'notice.group_decrease') return { badge: hasOp ? '移出' : '退群', tone: 'group', icon: 'user-minus', title: hasOp ? operator + ' 将 ' + targetName + ' 移出了群聊' : targetName + ' 退出了群聊', note: memberNote };
    if (topic === 'notice.group_ban') {
      if (meta.lift_ban || Number(meta.duration_ms) === 0) return { badge: '解除禁言', tone: 'chat', icon: 'shield', title: (hasOp ? operator + ' ' : '') + '解除了 ' + targetName + ' 的禁言', note: memberNote };
      return { badge: '禁言', tone: 'feed', icon: 'shield', title: (hasOp ? operator + ' ' : '') + '将 ' + targetName + (duration ? ' 禁言 ' + duration : ' 的禁言状态变更'), note: memberNote };
    }
    if (topic === 'notice.group_added') return { badge: '群变更', tone: 'group', icon: 'plug', title: '机器人加入了群聊' + (e.group_name ? '「' + e.group_name + '」' : '') };
    if (topic === 'notice.group_removed') return { badge: '群变更', tone: 'group', icon: 'plug', title: '机器人退出了群聊' + (e.group_name ? '「' + e.group_name + '」' : '') };
    if (topic === 'notice.friend_added') return { badge: '好友', tone: 'chat', icon: 'user-plus', title: targetName + ' 添加了机器人好友', note: memberNote };
    if (topic === 'notice.friend_removed') return { badge: '好友', tone: 'group', icon: 'user-minus', title: targetName + ' 删除了机器人好友', note: memberNote };
    if (topic === 'request.group') return { badge: '入群申请', tone: 'feed', icon: 'bell', title: targetName + ' 申请加入群聊', quote: e.text || meta.reason || '', note: memberNote };
    if (topic === 'request.friend') return { badge: '好友申请', tone: 'feed', icon: 'bell', title: targetName + ' 请求添加好友', quote: e.text || meta.reason || '', note: memberNote };
    if (topic === 'action.kick') return { badge: '移出成员', tone: 'group', icon: 'user-minus', title: '机器人将 ' + targetName + ' 移出群聊' + (meta.permanent ? '（永久）' : ''), note: memberNote };
    if (topic === 'action.mute') return { badge: '禁言', tone: 'feed', icon: 'shield', title: '机器人将 ' + targetName + (duration ? ' 禁言 ' + duration : ' 禁言'), note: memberNote };
    if (topic === 'action.title') return { badge: '头衔', tone: 'group', icon: 'pin', title: '机器人将 ' + targetName + ' 的群头衔设为「' + title + '」', note: memberNote };
    if (topic === 'action.title_clear') return { badge: '头衔', tone: 'group', icon: 'pin', title: '机器人清除了 ' + targetName + ' 的群头衔', note: memberNote };
    if (topic === 'action.recall') return { badge: '撤回', tone: 'media', icon: 'history', title: '机器人撤回了一条消息', note: meta.message_id ? '消息 ' + String(meta.message_id) : '' };
    if (topic === 'action.member_approve') return { badge: '审批', tone: 'chat', icon: 'check', title: '机器人通过了 ' + targetName + ' 的入群申请', note: memberNote };
    if (topic === 'action.member_reject') return { badge: '审批', tone: 'group', icon: 'close', title: '机器人拒绝了 ' + targetName + ' 的入群申请', note: memberNote };
    if (topic === 'action.group_quit') return { badge: '退群', tone: 'group', icon: 'user-minus', title: '机器人退出了群聊' };
    if (meta.event_type === 'guild-member-updated' || topic === 'event.guild.member.updated') {
      if (sub.includes('title') || title) return { badge: '头衔', tone: 'group', icon: 'pin', title: '群头衔更新 · ' + targetName + (title ? '：' + title : ''), note: meta.sub_type ? '类型 ' + meta.sub_type : '' };
      return { badge: '成员更新', tone: 'system', icon: 'user', title: '群成员资料更新 · ' + targetName, note: meta.sub_type ? '类型 ' + meta.sub_type : '' };
    }
    if (meta.event_type === 'message-updated' || topic === 'event.message.updated') return { badge: '编辑', tone: 'system', icon: 'note', title: userName + ' 编辑了一条消息', quote: e.text || '' };
    if (kind === 'notice') return { badge: '事件', tone: 'group', icon: 'pulse', title: (targetName !== '成员' ? targetName + ' · ' : '') + (topic.replace(/^notice\./, '') || '群通知'), note: meta.sub_type ? '类型 ' + meta.sub_type : '' };
    if (kind === 'request') return { badge: '请求', tone: 'feed', icon: 'bell', title: (targetName !== '成员' ? targetName + ' · ' : '') + (topic.replace(/^request\./, '') || '请求'), quote: e.text || meta.reason || '' };
    return { badge: '事件', tone: 'ai', icon: 'pulse', title: (targetName !== '成员' ? targetName + ' · ' : '') + (topic || '事件') + (sub ? '（' + sub + '）' : ''), quote: e.text || '', note: title ? '内容：' + title : '' };
  }
  function cleanEventText(raw) {
    let text = String(raw || '');
    if (!text) return '';
    if (/<\/?[a-z][^>]*>/i.test(text)) text = text.replace(/<[^>]*>/g, ' ').replace(/\s+/g, ' ').trim();
    return text;
  }
  function eventRowHtml(e) {
    const kind = String(e.kind || 'event');
    const info = eventInfo(e);
    const platform = eventPlatformLabel(e.platform);
    const conv = eventConversationLabel(e);
    const time = eventTime(e.ts);
    const isMessage = kind === 'message' || kind === 'outbound';
    const segs = eventSegmentsHtml(e);
    const head = '<div class="event-line"><span class="event-badge tone-' + info.tone + '">' + esc(info.badge) + '</span>' +
      '<span class="event-conv">' + esc(conv) + '</span>' +
      (platform ? '<span class="event-plat">' + esc(platform) + '</span>' : '') +
      (e.feature ? '<span class="event-feature">' + esc(e.feature) + '</span>' : '') +
      '<time class="event-time">' + esc(time) + '</time></div>';
    let body;
    if (isMessage) {
      const outbound = kind === 'outbound';
      const sender = outbound ? (e.user_name || e.feature || '知微') : (e.user_name || e.user_id || '未知成员');
      const showId = !outbound && e.user_name && e.user_id && e.user_name !== e.user_id;
      const mid = e.message_id ? String(e.message_id) : '';
      const who = '<div class="event-who"><b>' + esc(sender) + '</b>' + (showId ? '<span class="event-id">' + esc(e.user_id) + '</span>' : '') + (mid ? '<span class="event-msgid" title="消息 ID ' + esc(mid) + '">#' + esc(mid.slice(-8)) + '</span>' : '') + '</div>';
      const displayText = cleanEventText(e.text);
      const text = displayText ? '<div class="event-text">' + esc(displayText) + '</div>' : '';
      const empty = !displayText && !segs ? '<div class="event-text muted">（无文本内容）</div>' : '';
      body = who + text + (segs ? '<div class="event-media">' + segs + '</div>' : '') + empty;
    } else {
      const quote = info.quote || '';
      const quoteHtml = quote && quote !== info.title ? '<div class="event-quote">' + esc(quote) + '</div>' : '';
      const noteHtml = info.note ? '<div class="event-note">' + esc(info.note) + '</div>' : '';
      body = '<div class="event-text event-sentence">' + esc(info.title || '') + '</div>' + quoteHtml + noteHtml;
    }
    return '<article class="event-row kind-' + esc(kind) + ' etone-' + esc(info.tone) + '" data-event-id="' + esc(String(e.id || '')) + '">' +
      '<span class="event-glyph" aria-hidden="true"><svg class="ico" aria-hidden="true"><use href="#i-' + esc(info.icon) + '"/></svg></span>' +
      '<div class="event-main">' + head + body + '</div></article>';
  }
  function eventFeedHtml(rows, slice, limit) {
    if (!store.eventsData && store.eventsBusy) return '<div class="event-loading"><span class="spinner subtle"></span><span>正在读取消息与事件…</span></div>';
    if (store.eventsError && !eventsList().length) return '<div class="event-empty"><b>读取消息与事件失败</b><span>' + esc(store.eventsError) + '</span></div>';
    if (!eventsList().length) return '<div class="event-empty"><span class="event-empty-glyph" aria-hidden="true"><svg class="ico" aria-hidden="true"><use href="#i-chat"/></svg></span><b>还没有消息或群事件</b><span>群里收发消息、成员进群退群、禁言、撤回或机器人改头衔后，会按时间出现在这里；最新消息在最上面，系统日志保持独立，不会被消息刷屏。</span></div>';
    if (!rows.length) return '<div class="event-empty"><b>没有匹配的消息与事件</b><span>换个关键词，或把类型、会话与平台筛选调回全部。</span></div>';
    const more = rows.length > slice.length ? '<button type="button" class="event-more" data-action="events-more">显示更早的 ' + Math.min(200, rows.length - slice.length) + ' 条<small>共 ' + rows.length + ' 条匹配</small></button>' : '';
    return '<div class="event-rows">' + slice.map(eventRowHtml).join('') + '</div>' + more;
  }
  function eventCopyText() {
    return filteredEvents().slice().reverse().map((e) => {
      const info = eventInfo(e);
      const time = eventTime(e.ts);
      const plat = eventPlatformLabel(e.platform);
      const conv = eventConversationLabel(e);
      const head = '[' + time + ']' + (plat ? ' [' + plat + ']' : '') + ' [' + conv + '] [' + info.badge + ']';
      if (e.kind === 'message' || e.kind === 'outbound') return head + ' ' + (e.kind === 'outbound' ? (e.feature || '机器人') : (e.user_name || e.user_id || '未知成员')) + '：' + (cleanEventText(e.text) || eventSegmentsText(e));
      const extra = [info.title, info.quote, info.note].filter(Boolean).join(' · ');
      return head + ' ' + extra;
    }).join('\n');
  }
  function logTopBarOffset() {
    const bar = $('#topbar');
    return Math.max(48, bar ? bar.getBoundingClientRect().height : 56);
  }
  function logAnchorBox() {
    if (store.tab !== 'logs') return null;
    return store.logsMode === 'events' ? document.getElementById('event-entries') : document.getElementById('log-entries');
  }
  function atLogNewest() {
    const box = logAnchorBox();
    if (!box) return true;
    return box.getBoundingClientRect().top >= logTopBarOffset() - 16;
  }
  function scrollLogToNewest(smooth = false) {
    const box = logAnchorBox();
    if (!box) { try { window.scrollTo(0, 0); } catch {} return; }
    const top = Math.max(0, window.scrollY + box.getBoundingClientRect().top - logTopBarOffset() - 6);
    const reduce = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    try { window.scrollTo({ top, behavior: smooth && !reduce ? 'smooth' : 'auto' }); } catch { window.scrollTo(0, top); }
  }
  function setLogFollow(mode, on, opts = {}) {
    if (mode === 'events') {
      store.eventsFollow = !!on;
      if (opts.user) store.eventsUserPaused = !on;
      if (on) store.eventsAway = 0;
    } else {
      store.logFollow = !!on;
      if (opts.user) store.logUserPaused = !on;
      if (on) store.logsAway = 0;
    }
    const input = document.getElementById(mode === 'events' ? 'event-follow' : 'log-follow');
    if (input && input.checked !== !!on) input.checked = !!on;
    if (on) updateLogJumpPill();
  }
  function updateLogJumpPill() {
    const el = document.getElementById('log-jump-latest');
    if (!el) return;
    if (store.tab !== 'logs') { el.hidden = true; el.classList.remove('show'); return; }
    const events = store.logsMode === 'events';
    const away = events ? Number(store.eventsAway || 0) : Number(store.logsAway || 0);
    if (atLogNewest()) { el.hidden = true; el.classList.remove('show'); return; }
    el.hidden = false;
    const label = el.querySelector('.jump-label');
    if (label) label.textContent = away > 0 ? (away + ' 条新' + (events ? '消息' : '日志') + ' · 回到最新') : '回到最新';
    requestAnimationFrame(() => { if (!el.hidden) el.classList.add('show'); });
  }
  function eventViewKey() {
    return [store.eventsFilter, store.eventsQuery, store.eventsGroup, store.eventsPlatform].join('\u0001');
  }
  function syncEventGroupOptions() {
    const sel = $('#event-group');
    if (!sel) return;
    const opts = eventGroupOptions(eventsList());
    const sig = opts.map((o) => o.key + ':' + o.name).join('|');
    if (sel.dataset.sig === sig) return;
    const val = store.eventsGroup || '';
    sel.innerHTML = '<option value="">全部会话</option>' + opts.slice(0, 80).map((o) => '<option value="' + esc(o.key) + '"' + (o.key === val ? ' selected' : '') + '>' + esc(o.name + ' · ' + o.count + ' 条') + '</option>').join('');
    if (val && !opts.some((o) => o.key === val)) { store.eventsGroup = ''; sel.value = ''; }
    sel.dataset.sig = sig;
  }
  function updateEventMeta(rows, shown) {
    const totalAll = eventsList().length;
    const meta = $('#event-count');
    if (meta) setText(meta, rows.length === totalAll ? ('最新在上 · 显示 ' + shown + ' / ' + totalAll + ' 条') : ('最新在上 · 筛选 ' + rows.length + ' / ' + totalAll + ' 条 · 显示 ' + shown + ' 条'));
    const counts = eventCounts();
    document.querySelectorAll('[data-event-count]').forEach((el) => { const k = el.dataset.eventCount; setText(el, String(counts[k] || 0)); });
    const state = $('#event-stream-state');
    if (state) setText(state, store.eventStreamOn ? '实时推送中' : '轮询回退');
  }
  function updateEventView(opts = {}) {
    const box = $('#event-entries'); if (!box) return;
    syncEventGroupOptions();
    const rows = filteredEvents();
    const limit = Math.max(50, Math.min(1200, Number(store.eventRenderLimit) || 200));
    const newest = rows.slice(-limit).reverse();
    const fkey = eventViewKey() + '\u0002' + limit;
    const same = !opts.reset && box.dataset.filterKey === fkey && !!box.querySelector('.event-rows');
    const prevTop = Number(box.dataset.topId || 0);
    const prevTotal = Number(box.dataset.total || -1);
    const newTop = newest.length ? Number(newest[0].id || 0) : 0;
    const topH = logTopBarOffset();
    const atNew = atLogNewest();
    if (same && newTop === prevTop && prevTotal === rows.length) {
      updateEventMeta(rows, Number(box.dataset.count || newest.length));
      updateLogJumpPill();
      return;
    }
    let anchor = null;
    if (!atNew && same) {
      const lines = box.querySelectorAll('.event-row');
      for (let i = 0; i < lines.length; i++) {
        const r = lines[i].getBoundingClientRect();
        if (r.bottom > topH + 4) { anchor = { id: lines[i].dataset.eventId, top: r.top }; break; }
      }
    }
    let canPrepend = same && !opts.reset && prevTop > 0 && newTop > prevTop && newest.length && Number(newest[newest.length - 1].id || 0) <= prevTop && rows.some((e) => Number(e.id || 0) === prevTop);
    let inserted = 0;
    if (canPrepend) {
      const addedRows = rows.filter((e) => Number(e.id || 0) > prevTop);
      if (addedRows.length > 0 && addedRows.length <= 100) {
        const wrap = box.querySelector('.event-rows');
        wrap.insertAdjacentHTML('afterbegin', addedRows.slice().reverse().map(eventRowHtml).join(''));
        inserted = addedRows.length;
        const all = wrap.querySelectorAll('.event-row');
        for (let i = all.length - 1; i >= limit; i--) all[i].remove();
        const shown = wrap.querySelectorAll('.event-row').length;
        let more = box.querySelector('.event-more');
        const remain = rows.length - shown;
        if (remain > 0) {
          const html = '<button type="button" class="event-more" data-action="events-more">显示更早的 ' + Math.min(200, remain) + ' 条<small>共 ' + rows.length + ' 条匹配</small></button>';
          if (more) more.outerHTML = html; else box.insertAdjacentHTML('beforeend', html);
        } else if (more) more.remove();
        box.dataset.topId = String(newTop);
        box.dataset.count = String(shown);
        box.dataset.total = String(rows.length);
        if (!atNew) store.eventsAway = Number(store.eventsAway || 0) + inserted;
      } else {
        canPrepend = false;
      }
    }
    if (!canPrepend) {
      box.innerHTML = eventFeedHtml(rows, newest, limit);
      box.dataset.filterKey = fkey;
      box.dataset.topId = String(newTop);
      box.dataset.count = String(newest.length);
      box.dataset.total = String(rows.length);
      if (opts.reset) store.eventsAway = 0;
      else if (!atNew && prevTop > 0 && newTop > prevTop) {
        const added = rows.filter((e) => Number(e.id || 0) > prevTop).length;
        if (added) store.eventsAway = Number(store.eventsAway || 0) + added;
      }
    }
    if (anchor) {
      const escaped = window.CSS && CSS.escape ? CSS.escape(anchor.id) : String(anchor.id).replace(/"/g, '\\"');
      const el = box.querySelector('.event-row[data-event-id="' + escaped + '"]');
      if (el) window.scrollBy(0, el.getBoundingClientRect().top - anchor.top);
    }
    if (opts.toNewest) { setLogFollow('events', true, { user: true }); scrollLogToNewest(true); }
    updateEventMeta(rows, Number(box.dataset.count || newest.length));
    updateLogJumpPill();
  }
  async function loadEvents(silent = false) {
    if (store.eventsBusy) return;
    store.eventsBusy = true;
    if (!silent) setBusy(1);
    try {
      const after = silent && store.eventsData && eventsList().length ? Number(store.eventsData.latest_id || 0) : 0;
      const data = after
        ? await api('/api/events?after_id=' + encodeURIComponent(String(after)) + '&limit=500')
        : await api('/api/events?limit=1500');
      if (after) {
        const incoming = Array.isArray(data.events) ? data.events : [];
        if (incoming.length) {
          const byId = new Map();
          for (const e of eventsList()) byId.set(e.id, e);
          for (const e of incoming) byId.set(e.id, e);
          const merged = Array.from(byId.values()).sort((a, b) => Number(a.id || 0) - Number(b.id || 0)).slice(-5000);
          store.eventsData = Object.assign({}, store.eventsData, data, { events: merged, total: merged.length });
        }
      } else {
        store.eventsData = data;
      }
      store.eventsError = ''; store.dataRev += 1;
      if (store.tab === 'logs' && store.logsMode === 'events') {
        if (silent && $('#event-entries')) updateEventView();
        else render(true);
      }
    } catch (e) {
      store.eventsError = e.message || String(e);
      if (store.tab === 'logs' && store.logsMode === 'events') render(true);
    } finally { store.eventsBusy = false; if (!silent) setBusy(-1); }
  }
  function appendEvents(list) {
    if (!Array.isArray(list) || !list.length) return;
    if (!store.eventsData) store.eventsData = { ok: true, events: [], counts: {}, latest_id: 0, total: 0 };
    const current = eventsList();
    const seen = new Set(current.map((e) => e.id));
    let changed = false;
    for (const e of list) {
      if (!e || e.id === undefined || seen.has(e.id)) continue;
      current.push(e); seen.add(e.id); changed = true;
    }
    if (!changed) return;
    current.sort((a, b) => Number(a.id || 0) - Number(b.id || 0));
    if (current.length > 5000) current.splice(0, current.length - 5000);
    store.eventsData.events = current;
    store.eventsData.total = current.length;
    store.eventsData.latest_id = Number(current[current.length - 1].id || 0);
    if (store.tab === 'logs' && store.logsMode === 'events' && $('#event-entries')) proScheduleEventFlush();
  }
  function openEventStream() {
    if (typeof EventSource === 'undefined' || store.eventStream) return;
    const after = store.eventsData ? Number(store.eventsData.latest_id || 0) : 0;
    const qs = [];
    if (token) qs.push('t=' + encodeURIComponent(token));
    if (after) qs.push('after_id=' + encodeURIComponent(String(after)));
    const es = new EventSource('/api/events/stream' + (qs.length ? '?' + qs.join('&') : ''));
    store.eventStream = es;
    es.addEventListener('ready', () => {
      store.eventStreamOn = true;
      const el = $('#event-stream-state'); if (el) setText(el, '实时推送中');
      if (after) loadEvents(true).catch(() => {});
    });
    es.onmessage = (ev) => {
      try {
        const msg = JSON.parse(ev.data || '{}');
        const list = Array.isArray(msg.events) ? msg.events : (msg.event ? [msg.event] : []);
        appendEvents(list);
      } catch {}
    };
    es.onerror = () => {
      store.eventStreamOn = false;
      const el = $('#event-stream-state'); if (el) setText(el, '连接中断，重连中');
    };
  }
  function proScheduleEventFlush() {
    if (store.eventFlushTimer) return;
    store.eventFlushTimer = setTimeout(() => {
      store.eventFlushTimer = null;
      if (store.tab === 'logs' && store.logsMode === 'events' && !store.sheet && $('#event-entries')) updateEventView();
    }, 240);
  }
  async function switchLogsMode(mode) {
    if (mode !== 'events' && mode !== 'system') return;
    if (store.logsMode === mode) return;
    if (store.logsMode === 'events') closeEventStream(); else closeLogStream();
    store.logsMode = mode;
    if (mode === 'events') { store.eventsFollow = true; store.eventsUserPaused = false; store.eventsAway = 0; }
    else { store.logFollow = true; store.logUserPaused = false; store.logsAway = 0; }
    if (mode === 'events' && !store.eventsData) await loadEvents(false);
    else render(true);
    if (store.logsMode !== mode) return;
    if (store.tab === 'logs') {
      ensureLogStream();
      if (mode === 'events') updateEventView({ reset: true }); else updateLogView({ reset: true });
      updateLogJumpPill();
    }
  }
  function ensureLogStream() {
    if (store.tab !== 'logs') return;
    if (store.logsMode === 'events') openEventStream();
    else openLogStream();
  }
  function renderSystemLogsPane() {
    if (!store.logsData) return '<section class="log-pane system-pane" role="tabpanel" aria-label="系统日志"><div class="card"><div class="skeleton"></div></div></section>';
    const files = store.logsData.files || [];
    const activeLevel = store.logLevel || '';
    const levels = [['', '全部'], ['info', '信息'], ['warn', '警告'], ['error', '错误'], ['debug', '调试']];
    return '<section class="log-pane system-pane" role="tabpanel" aria-label="系统日志"><div class="card">' +
      '<div class="log-toolbar"><input class="input" id="log-query" data-log="query" type="search" placeholder="搜索日志内容或来源" aria-label="搜索日志" value="' + esc(store.logQuery) + '" autocomplete="off">' +
      '<select class="input" id="log-level" data-log="level" aria-label="日志级别">' + levels.map(([v, l]) => '<option value="' + v + '" ' + (activeLevel === v || (v === '' && activeLevel === 'all') ? 'selected' : '') + '>' + l + '</option>').join('') + '</select>' +
      '<select class="input" id="log-file" data-log="file" aria-label="日志来源"><option value="">全部来源</option>' + files.map((f) => '<option value="' + esc(f.name) + '" ' + (store.logFile === f.name ? 'selected' : '') + '>' + esc(f.name.replace(/^plugin-/, '').replace(/\.log$/, '')) + '</option>').join('') + '</select>' +
      '</div>' +
      (store.logsError ? '<div class="notice err">' + esc(store.logsError) + '</div>' : '') +
      '<div class="log-meta"><span id="log-count">最新在上 · 显示 ' + Math.min(800, filteredLogs().length) + ' / ' + filteredLogs().length + ' 条</span><label class="log-follow-toggle"><span>跟随最新</span><span class="switch"><input type="checkbox" id="log-follow" data-log="follow" ' + (store.logFollow ? 'checked' : '') + ' aria-label="跟随最新日志"><span class="track"></span><span class="thumb"></span></span></label></div>' +
      '<div class="log-meta"><span>共 ' + files.length + ' 个日志文件 · 最近 ' + (store.logsData.returned || 0) + ' 行 · <span id="log-stream-state">' + (store.logStreamOn ? '实时推送中' : '轮询回退') + '</span></span><span>按时间合并 · 已脱敏</span></div>' +
      '<div class="log-view" id="log-entries" tabindex="0" aria-label="运行日志列表">' + logEntriesHtml() + '</div></div></section>';
  }
  function renderEventsPane() {
    const all = eventsList();
    const counts = eventCounts();
    const filter = store.eventsFilter || 'all';
    const platform = store.eventsPlatform || '';
    const chip = (id, label, icon) => '<button type="button" class="event-chip' + (filter === id ? ' active' : '') + '" data-action="event-filter" data-filter="' + id + '" aria-pressed="' + (filter === id) + '">' +
      (icon ? '<svg class="ico ico-sm" aria-hidden="true"><use href="#i-' + icon + '"/></svg>' : '') + '<span>' + esc(label) + '</span><b data-event-count="' + id + '">' + (counts[id] || 0) + '</b></button>';
    const groupOpts = eventGroupOptions(all);
    const groupVal = store.eventsGroup || '';
    const groupSelect = '<select class="input" id="event-group" aria-label="筛选会话" data-sig="' + esc(groupOpts.map((o) => o.key + ':' + o.name).join('|')) + '"><option value="">全部会话</option>' + groupOpts.slice(0, 80).map((o) => '<option value="' + esc(o.key) + '"' + (o.key === groupVal ? ' selected' : '') + '>' + esc(o.name + ' · ' + o.count + ' 条') + '</option>').join('') + '</select>';
    const platSelect = '<select class="input" id="event-platform" aria-label="筛选平台"><option value="">全部平台</option><option value="qq"' + (platform === 'qq' ? ' selected' : '') + '>QQ</option><option value="wechat"' + (platform === 'wechat' ? ' selected' : '') + '>微信</option></select>';
    const limit = Math.min(1200, Number(store.eventRenderLimit) || 200);
    const rows = filteredEvents();
    const slice = rows.slice(-limit).reverse();
    return '<section class="log-pane event-pane" role="tabpanel" aria-label="消息与事件"><div class="card event-panel">' +
      '<div class="event-tools"><label class="event-search"><svg class="ico" aria-hidden="true"><use href="#i-search"/></svg><input class="input" id="event-query" type="search" placeholder="搜索群名、成员、消息或插件" aria-label="搜索消息与事件" value="' + esc(store.eventsQuery) + '" autocomplete="off"></label>' + groupSelect + platSelect + '</div>' +
      '<div class="event-chips" role="group" aria-label="事件类型">' + chip('all', '全部', '') + chip('chat', '消息', 'chat') + chip('event', '事件', 'pulse') + chip('outbound', '发出', 'send') + '</div>' +
      (store.eventsError ? '<div class="notice err">' + esc(store.eventsError) + '</div>' : '') +
      '<div class="log-meta"><span class="event-meta-left"><span id="event-count">最新在上 · —</span><span id="event-stream-state" class="event-stream-pill">' + (store.eventStreamOn ? '实时推送中' : '轮询回退') + '</span></span><label class="log-follow-toggle"><span>跟随最新</span><span class="switch"><input type="checkbox" id="event-follow" data-log="follow" ' + (store.eventsFollow ? 'checked' : '') + ' aria-label="跟随最新消息与事件"><span class="track"></span><span class="thumb"></span></span></label></div>' +
      '<div class="event-view" id="event-entries" tabindex="0" aria-label="消息与事件列表">' + eventFeedHtml(rows, slice, limit) + '</div>' +
      '</div></section>';
  }
  function renderLogs() {
    const mode = store.logsMode || 'system';
    const eventsMode = mode === 'events';
    const seg = '<div class="log-seg" role="tablist" aria-label="日志类型">' +
      '<button type="button" role="tab" class="log-seg-btn' + (eventsMode ? ' active' : '') + '" data-action="logs-mode" data-mode="events" aria-selected="' + eventsMode + '"><svg class="ico" aria-hidden="true"><use href="#i-chat"/></svg><span>消息与事件</span><i class="log-seg-mark">消息</i></button>' +
      '<button type="button" role="tab" class="log-seg-btn' + (!eventsMode ? ' active' : '') + '" data-action="logs-mode" data-mode="system" aria-selected="' + (!eventsMode) + '"><svg class="ico" aria-hidden="true"><use href="#i-terminal"/></svg><span>系统日志</span><i class="log-seg-mark">排障</i></button>' +
      '</div>';
    const actions = '<div class="page-actions"><button class="mini-btn" data-action="logs-refresh" aria-label="刷新当前列表">刷新</button><button class="mini-btn" data-action="logs-copy" aria-label="复制当前筛选结果">复制</button><button class="mini-btn" data-action="logs-export" aria-label="导出当前筛选结果">导出</button></div>';
    const sub = eventsMode
      ? '群聊消息、成员进群退群、禁言、撤回、头衔与机器人动作单独成轨；最新的在最上面，进入即跟随最新，内容已脱敏。'
      : '合并宿主与插件运行日志，最新的在最上面并自动跟随；可搜索、按级别与来源筛选，不会被聊天消息刷屏。';
    const head = '<header class="page-head"><div class="page-head-text"><h1 class="page-title" tabindex="-1">实时日志</h1><p class="page-sub">' + sub + '</p></div>' + actions + '</header>';
    const pane = eventsMode ? renderEventsPane() : renderSystemLogsPane();
    return '<div class="page logs-page">' + head + seg + pane + '</div>';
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
    try { store.auditData = await api('/api/audit?limit=300'); store.auditError = ''; store.dataRev += 1; if (store.tab === 'audit') render(true); }
    catch (e) { store.auditError = e.message || String(e); if (store.tab === 'audit') render(true); }
    finally { store.auditBusy = false; if (!silent) setBusy(-1); }
  }
  function renderAudit() {
    const items = (store.auditData && store.auditData.items) || [];
    return '<div class="page"><header class="page-head"><div class="page-head-text"><h1 class="page-title" tabindex="-1">审计记录</h1><p class="page-sub">控制面板动作、配置修改、备份恢复与管理操作留痕（最近 300 条）。</p></div><div class="page-actions"><button class="mini-btn" data-action="audit-refresh">刷新</button></div></header><div class="card">' +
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
      store.migrateError = ''; store.dataRev += 1;
    } catch (e) { store.migrateError = e.message || String(e); }
    finally { store.migrateBusy = false; setBusy(-1); if (store.tab === 'migrate') render(true); }
  }

  async function loadBackups(silent = false) {
    if (!silent) setBusy(1);
    try { store.backups = await api('/api/config/backups'); store.backupsError = ''; store.dataRev += 1; if (store.tab === 'backups') render(true); }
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
    return '<div class="page"><header class="page-head"><div class="page-head-text"><h1 class="page-title" tabindex="-1">配置备份</h1><p class="page-sub">每次保存配置、设置与恢复前自动备份原 config.toml（保留最近 40 份）；可查看脱敏差异并一键恢复。</p></div><div class="page-actions"><button class="mini-btn primary" data-action="backup-create">立即备份</button><button class="mini-btn" data-action="backups-refresh">刷新</button></div></header><div class="card">' +
      (store.backupsError ? '<div class="notice err">' + esc(store.backupsError) + '</div>' : '') +
      (store.backups === null ? '<div class="empty-inline">正在读取备份…</div>' : (list.length ? '<div class="kv-list">' + list.map((b) => '<div class="backup-item"><div class="backup-meta"><b>' + esc(b.id) + '</b><span>' + esc(cnTime(b.created_at, true)) + ' · ' + esc(b.reason || '') + ' · ' + fmtSize(b.size) + '</span></div><div class="card-actions" style="margin:0"><button class="mini-btn" data-action="backup-diff" data-id="' + esc(b.id) + '">查看差异</button><button class="mini-btn" data-action="backup-restore" data-id="' + esc(b.id) + '">恢复此备份</button></div></div>').join('') + '</div>' : '<div class="empty-inline">还没有配置备份；首次保存设置或手动备份后会出现在这里</div>')) + '</div>' + detailHtml + '</div>';
  }

  function stickerSrc(id, width) {
    const q = [];
    if (token) q.push('t=' + encodeURIComponent(token));
    if (width) q.push('w=' + width);
    return '/api/social/stickers/' + encodeURIComponent(id) + '/image' + (q.length ? '?' + q.join('&') : '');
  }
  function stickerSourceName(src) {
    return ({ ambient: '群聊收藏', oai: 'AI 房间', console: '控制台添加' })[src] || (src || '未知来源');
  }
  function stickerGalleryHtml(stickers) {
    const all = Array.isArray(stickers) ? stickers : [];
    const showSearch = all.length > 6;
    const q = showSearch ? (store.stickerQuery || '').trim().toLowerCase() : '';
    const list = q ? all.filter((s) => (String(s.label || '') + ' ' + stickerSourceName(s.source) + ' ' + String(s.group || '')).toLowerCase().includes(q)) : all;
    const busy = store.stickerBusy;
    const head = '<div class="sticker-head"><div class="sticker-title-row"><h2>共享表情库</h2>' +
      '<div class="sticker-tools"><button class="tonal-btn" type="button" data-action="sticker-autotag"' + (busy === 'autotag' ? ' disabled' : '') + '>' + (busy === 'autotag' ? '标注中…' : '自动补标签') + '</button>' +
      '<button class="tonal-btn primary" type="button" data-action="sticker-upload"' + (busy === 'upload' ? ' disabled' : '') + '>' + (busy === 'upload' ? '添加中…' : '添加表情') + '</button>' +
      '<input class="sticker-file" type="file" accept="image/png,image/jpeg,image/webp,image/gif" multiple hidden aria-hidden="true" tabindex="-1"></div></div>' +
      '<p class="sticker-sub">oai 与 ambient 共用：群里出现图片会自动收进来并让视觉模型补标签；点一张可预览、改标签或删除，改过的名字不会被自动覆盖。</p></div>';
    if (!all.length) {
      return '<div class="card sticker-card" aria-label="共享表情库">' + head +
        '<div class="sticker-empty"><span class="sticker-empty-glyph" aria-hidden="true">表</span><div><b>表情库还空着</b><span>群里有人发图会自动收进来；也可以从相册添加自己的表情，模型贴图时会按这里的标签挑。</span></div></div></div>';
    }
    const search = showSearch ? '<label class="sticker-search"><input class="input" id="sticker-search" type="search" placeholder="搜索标签、来源或群号" aria-label="搜索表情" value="' + esc(store.stickerQuery || '') + '" autocomplete="off"></label>' : '';
    const progress = busy === 'upload' && store.stickerProgress ? '<div class="sticker-progress" role="status" aria-live="polite">' + esc(store.stickerProgress) + '</div>' : '';
    const grid = list.length ? '<ul class="sticker-grid" aria-label="共享表情">' + list.map((s) => {
      const id = s.id; const label = s.label || '表情'; const uses = Number(s.uses || 0);
      return '<li class="sticker-tile"><button type="button" class="sticker-open" data-action="sticker-open" data-id="' + esc(String(id)) + '" aria-label="查看表情 ' + esc(label) + '">' +
        '<span class="sticker-thumb"><img src="' + esc(stickerSrc(id, 320)) + '" alt="' + esc(label) + '" loading="lazy" decoding="async"></span>' +
        '<span class="sticker-label">' + esc(label) + '</span><span class="sticker-meta">' + (uses ? '用过 ' + uses + ' 次' : esc(stickerSourceName(s.source))) + '</span></button></li>';
    }).join('') + '</ul>' : '<div class="sticker-empty small"><span>没有找到匹配的表情</span></div>';
    return '<div class="card sticker-card" aria-label="共享表情库">' + head + search + progress + grid +
      (q ? '<div class="sticker-match">匹配 ' + list.length + ' / ' + all.length + ' 张</div>' : '') + '</div>';
  }
  function renderStickerDetail(s) {
    const id = s && s.id;
    const busy = store.stickerBusy === ('detail-' + id);
    const uses = Number((s && s.uses) || 0);
    const size = s && s.width && s.height ? (s.width + ' × ' + s.height) : '';
    const added = s && s.added_at ? cnTime(s.added_at) : '—';
    return '<div class="sticker-detail">' +
      '<div class="sticker-stage"><img class="sticker-large" src="' + esc(stickerSrc(id, 0)) + '" alt="' + esc((s && s.label) || '表情') + '"></div>' +
      '<div class="sticker-facts"><span class="chip on">#' + esc(String(id || '')) + '</span><span class="chip">' + esc(stickerSourceName(s && s.source)) + '</span>' +
      (uses ? '<span class="chip ok">用过 ' + uses + ' 次</span>' : '<span class="chip">还没用过</span>') +
      (s && s.label_auto ? (s.vision_at ? '<span class="chip ok">视觉自动标签</span>' : '<span class="chip">待自动标签</span>') : '<span class="chip">手动标签</span>') +
      (size ? '<span class="chip">' + esc(size) + '</span>' : '') + '<span class="chip">' + esc(added) + ' 收藏</span></div>' +
      '<div class="form-row"><label for="sticker-label-edit">标签</label><input class="input" id="sticker-label-edit" maxlength="24" autocomplete="off" placeholder="一句话说明它长什么样、什么场合发" value="' + esc((s && s.label) || '') + '"><div class="hint">模型靠这个标签挑图：写清画面与情绪（如「猫猫捂嘴笑」「无语凝噎」），最多 24 字。</div></div>' +
      '<div class="sticker-detail-actions"><button class="tonal-btn primary" type="button" data-action="sticker-save-label" data-id="' + esc(String(id || '')) + '"' + (busy ? ' disabled' : '') + '>' + (busy ? '保存中…' : '保存标签') + '</button>' +
      '<button class="tonal-btn outline danger" type="button" data-action="sticker-delete" data-id="' + esc(String(id || '')) + '"' + (busy ? ' disabled' : '') + '>删除表情</button></div></div>';
  }
  async function uploadStickerFiles(files) {
    const list = Array.from(files || []).filter((f) => !f.type || f.type.startsWith('image/') || /\.(png|jpe?g|webp|gif)$/i.test(f.name || ''));
    if (!list.length) { toast('只支持 PNG / JPEG / GIF / WebP 图片', true); return; }
    if (store.stickerBusy) return;
    store.stickerBusy = 'upload';
    let added = 0, dup = 0;
    const fails = [];
    try {
      for (let i = 0; i < list.length; i++) {
        const file = list[i];
        store.stickerProgress = list.length > 1 ? ('正在添加 ' + (i + 1) + ' / ' + list.length + '：' + (file.name || '图片')) : ('正在添加：' + (file.name || '图片'));
        render(true);
        const stem = String(file.name || '').replace(/\.[^.]+$/, '').trim().slice(0, 24);
        try {
          const res = await api('/api/social/stickers?name=' + encodeURIComponent(file.name || 'sticker') + '&label=' + encodeURIComponent(stem), { method: 'POST', raw: true, body: file, contentType: file.type || 'application/octet-stream' });
          if (res && res.duplicate) dup += 1; else added += 1;
        } catch (e) {
          fails.push((file.name || '图片') + '：' + String((e && e.message) || e).slice(0, 80));
        }
      }
    } finally {
      store.stickerBusy = ''; store.stickerProgress = '';
    }
    await loadAmbient(true);
    render(true);
    if (fails.length) toast('有 ' + fails.length + ' 张没添加成功：' + fails[0], true);
    else if (added) toast('已添加 ' + added + ' 张表情' + (dup ? '（' + dup + ' 张库里已有）' : ''));
    else if (dup) toast('这些表情库里已经有了');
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
        stickerGalleryHtml(stickers) +
        '<div class="section-head" style="margin-top:16px"><h2>最近搭话记录</h2><span>' + chats.length + ' 个会话</span></div>' +
        (chats.length ? chats.map((c) => {
          const lp = c.learn_profile || {};
          const identityRows = [
            (c.group_name ? '<div class="kv-row"><div class="kv-key">群名</div><div class="kv-val">' + esc(c.group_name) + '</div></div>' : ''),
            ((c.bot_name || c.bot_title) ? '<div class="kv-row"><div class="kv-key">群内身份</div><div class="kv-val">' + esc(c.bot_name || '（未知）') + (c.bot_title ? ' · 头衔「' + esc(c.bot_title) + '」' : '') + '</div></div>' : ''),
            (c.avatar_note ? '<div class="kv-row"><div class="kv-key">你的头像</div><div class="kv-val">' + esc(c.avatar_note) + '</div></div>' : ''),
            ((c.members || []).filter((m) => m.note).length ? '<div class="kv-row"><div class="kv-key">群友头像</div><div class="kv-val">' + (c.members || []).filter((m) => m.note).slice(0, 4).map((m) => esc((m.name || m.user) + '：' + m.note)).join('；') + '</div></div>' : '')
          ].join('');
          const memoryRows = identityRows + [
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
        }).join('') : '<div class="card"><div class="empty-inline">还没有搭话记录</div></div>');
    }
    return '<div class="page"><header class="page-head"><div class="page-head-text"><h1 class="page-title" tabindex="-1">角色与记录</h1><p class="page-sub">人设、本体、群规、语感四个文件可直接编辑并热生效；另可查看世界状态、共享表情库与近期搭话记录。</p></div><div class="page-actions"><button class="mini-btn" data-action="ambient-refresh">刷新</button><button class="mini-btn" data-action="open-plugin-config" data-id="ambient">编辑 ambient 配置</button></div></header>' +
      (store.ambientError ? '<div class="notice err">' + esc(store.ambientError) + '</div>' : '') +
      '<div class="card"><nav class="settings-tabs" role="tablist" aria-label="ambient 分区"><button class="settings-tab" role="tab" aria-selected="' + (tab === 'files') + '" data-action="ambient-tab" data-atab="files">人设与规则</button><button class="settings-tab" role="tab" aria-selected="' + (tab === 'records') + '" data-action="ambient-tab" data-atab="records">世界与记录</button></nav></div>' +
      '<div>' + body + '</div></div>';
  }
  async function loadOai(silent = false) {
    if (!silent) setBusy(1);
    try {
      const oaiRes = await api('/api/plugins/oai/panel/oai_console');
      store.oaiData = (oaiRes && oaiRes.data) ? oaiRes.data : oaiRes;
      store.oaiError = ''; store.dataRev += 1;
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
    const toolChoices = [['off', 'off · 无工具'], ['web', 'web · 联网搜索与读取'], ['full', 'full · 全量智能体']];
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
    return '<div class="page"><header class="page-head"><div class="page-head-text"><h1 class="page-title" tabindex="-1">AI 供应商与房间</h1><p class="page-sub">' + hint + '。</p></div></header>' +
      (store.oaiError ? '<div class="notice err">' + esc(store.oaiError) + '</div>' : '') +
      '<div class="card"><nav class="settings-tabs" role="tablist" aria-label="OAI 分区">' + tabs.map(([id, label]) => '<button class="settings-tab" role="tab" aria-selected="' + (tab === id) + '" data-action="oai-tab" data-otab="' + id + '">' + esc(label) + '</button>').join('') + '</nav></div>' +
      '<div>' + body + '</div></div>';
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
    if (tab === 'home') {
      return JSON.stringify([tab, store.query, store.homeLimit, d.host.satori_accounts,
        (d.satori?.connections || []).map(connLive), d.receipts_summary?.failed, d.receipts_summary?.unresolved,
        d.jobs?.counts, recentPlugins(), d.plugins.map(p => [p.id,p.version,p.pinned,pluginAllDisabled(p),pluginHasErrors(p)]),
        (d.catalog || []).map(e => [e.id,e.version,e.version_epoch])]);
    }
    if (tab === 'installed') {
      const plugins = d.plugins.map(p => [p.id,p.version,p.display_name,p.pinned,pluginAllDisabled(p),pluginHasErrors(p)]);
      return JSON.stringify([tab, store.query, store.sectionFilter, store.quickFilter, store.sorts.installed, plugins, updateEntries().map(r => r.pkg.id)]);
    }
    if (tab === 'available') {
      const cat = (d.catalog || []).map((e) => [e.id, e.version, e.version_epoch, e.display_name, e.summary, e.tagline, e.size, e.section, e.rank, e.panel_count, (e.permissions || []).length, (e.features || []).length]);
      return JSON.stringify(['available', store.query, store.sectionFilter, store.quickFilter, store.sorts && store.sorts.available, cat, (d.plugins || []).map((p) => [p.id, p.version, p.version_epoch])]);
    }
    if (tab === 'updates') {
      const updates = updateEntries().filter(({ entry, pkg }) => matchesText(pluginSearchText(pkg) + (entry.summary || ''), store.query)).map(({ entry, pkg }) => [pkg.id, pkg.version, pkg.pinned, entry.version, entry.summary, entry.size, (entry.permissions || []).length]);
      return JSON.stringify(['updates', store.query, d.update || {}, d.update_remote || {}, d.update_status || {}, d.console_version || '', d.core_update || {}, !!d.core_rollback_available, updates, (d.catalog || []).length]);
    }
    if (tab === 'jobs') {
      const jobs = (store.jobs || []).map((j) => [j.id, j.status, j.feature, j.kind, j.created_at, j.started_at, j.finished_at, j.attempts, j.max_attempts, j.error || '', j.op_key || '']);
      return JSON.stringify(['jobs', store.jobsFilter, store.jobsError, store.jobsSummary && store.jobsSummary.counts, store.jobsLimit, store.jobs === null ? 0 : 1, jobs]);
    }
    if (tab === 'recovery') {
      const doc = store.doctor || d.doctor || {};
      const sig = ['recovery', d.host.version, doc.ok, doc.platform || {}, (d.satori && d.satori.connections) || [], (d.workers || []).map((w) => [w.feature, w.version, w.pid, w.alive, w.inflight]), d.worker_errors || [], store.receipts, store.failedReceipts, store.failedDismissed, store.unverifiedReceipts, store.receiptBusy, store.failFilter, store.receiptsError, store.failedError, store.tasksError, store.tasks, store.tasksExpanded, store.failedDismissedOpen, store.unverifiedOpen, store.lastReconcile, d.receipts_summary];
      return JSON.stringify(sig);
    }
    if (tab === 'config') {
      const ps = (d.plugins || []).map((p) => [p.id, p.version, p.display_name, p.rank, p.section, (p.features || []).map((f) => [f.id, f.enabled, f.config_errors || []]), (p.panels || []).length, (p.config_schema || []).length]);
      return JSON.stringify(['config', store.query, store.sectionFilter, store.quickFilter, store.sorts && store.sorts.config, ps]);
    }
    if (tab === 'logs') return JSON.stringify(['logs', store.logsMode, store.logsError, store.logsData ? ((store.logsData.entries || []).length + ':' + (store.logsData.returned || 0)) : 'loading', store.eventsError, store.eventsData ? ((eventsList().length) + ':' + (store.eventsData.latest_id || 0)) : 'loading', store.eventsFilter, store.eventsQuery, store.eventsGroup, store.eventsPlatform]);
    return JSON.stringify([tab, store.dataRev]);
  }
  function renderConnectionIssue() {
    document.body.dataset.boot = 'offline';
    if (store.pageCache) store.pageCache.clear();
    const unauthorized = !!store.connUnauthorized || /unauthorized/i.test(store.connError || '');
    const title = unauthorized ? '需要控制台访问口令' : '暂时无法连接宿主';
    const body = unauthorized
      ? '控制台只监听本机回环地址。请在 Termux 执行 acumen console（或打开 state/console-url.txt 里的完整地址）；首次打开后会自动记住登录。'
      : '无法读取宿主状态。宿主可能正在重启或暂时繁忙，页面会自动重试，也可以点下方按钮立即重试。';
    const html = '<div class="page"><div class="card issue-card"><div class="issue-brand"><svg class="help-logo" viewBox="0 0 512 512" aria-hidden="true"><use href="#i-logo"/></svg><div><b>知微</b><span>本机控制台</span></div></div><div class="switch-row" style="padding-top:0"><div><div class="label">' + title + '</div><div class="hint">' + body + '</div>' + (store.connError && !unauthorized ? '<div class="hint">最近错误：' + esc(store.connError) + '</div>' : '') + '</div></div><div class="card-actions"><button class="tonal-btn primary" data-action="retry-connection">重新连接</button></div></div></div>';
    const content = $('#content');
    const key = 'issue:' + (store.connError || '');
    if (content && store.lastSig !== key) { store.lastSig = key; content.innerHTML = html; }
    const row = document.querySelector('.search-row'); if (row) row.hidden = true;
  }
  function pageTitleFor(tab) {
    return ({ home: '总览', installed: '我的功能', memory: '记忆', jobs: '后台任务', settings: '系统设置', appearance: '外观与主题', logs: '实时日志', available: '发现新功能', updates: '更新与版本', recovery: '运行状态', config: '全部插件配置', audit: '审计记录', migrate: '迁移与核验', backups: '配置备份', ambient: '角色与记录', oai: 'AI 供应商与房间' })[tab] || '知微';
  }
  function updateTopbarTitle() {
    const el = $('#topbar-title');
    if (!el) return;
    const tab = store.tab;
    const label = pageTitleFor(tab);
    if (el.textContent !== label) el.textContent = label;
    document.title = (tab === 'home' ? '知微 · 控制台' : label + ' · 知微');
  }
  function updateNavActive() {
    const destination = ({ available: 'installed', config: 'installed', oai: 'installed', ambient: 'installed', appearance: 'settings',
      updates: 'settings', recovery: 'settings', logs: 'settings', audit: 'settings', migrate: 'settings', backups: 'settings' })[store.tab] || store.tab;
    document.body.dataset.tab = store.tab;
    document.querySelectorAll('.rail-more button').forEach(b => b.classList.toggle('active', b.dataset.to === store.tab));
    const dock = $('.nav-dock');
    const previous = dock ? (dock.dataset.activeTab || '') : '';
    document.querySelectorAll('.nav-item').forEach((b) => {
      const active = b.dataset.tab === destination;
      setCls(b, 'active', active);
      if (active) { if (b.getAttribute('aria-current') !== 'page') b.setAttribute('aria-current', 'page'); } else if (b.hasAttribute('aria-current')) b.removeAttribute('aria-current');
    });
    if (dock) dock.dataset.activeTab = destination;
    if (previous !== destination || !$('#dock-indicator')?.dataset.painted) scheduleNavPill(!!previous && previous !== destination);
  }
  function updateVolatile() {
    const d = store.data; if (!d) return;
    if (store.tab !== 'recovery') return;
    const hint = $('#rec-host-hint');
    if (hint) { const cs = (d.satori && d.satori.connections) || []; const on = cs.filter(connLive).length; setText(hint, '已稳定运行 ' + fmtUptime(d.host.uptime_seconds) + ' · ' + on + '/' + cs.length + ' 个账号在线'); }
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
        if (panel.firstChild && panel.firstChild.nodeType === 3 && panel.childNodes.length === 1) panel.firstChild.nodeValue = text;
        else panel.textContent = text;
        panel.scrollTop = atBottom ? panel.scrollHeight : top;
      }
    }
  }

  let navPreload = 0;
  let navSeq = 0;
  function animatePageEnter(stageEl) {
    if (!stageEl) return;
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    // shadcn 风格短淡入：新旧页不叠层、不做覆盖式横移或长页缩放；只在页面容器上做短促透明度淡入，
    // 首帧始终可见（从 45% 起）。上一轮已收尾时直接加类即可触发动画，不再强制同步布局
    // （强制 reflow 是切页路径里最贵的一步）；仅极速连点时重启动画。
    if (stageEl.classList.contains('enter')) {
      stageEl.classList.remove('enter');
      try { stageEl.getAnimations().forEach((a) => { if (a.animationName === 'zw-page-enter') a.cancel(); }); } catch {}
      void stageEl.offsetWidth;
    }
    stageEl.classList.add('enter');
    const cleanup = () => {
      stageEl.classList.remove('enter');
      stageEl.removeEventListener('animationend', onEnd);
    };
    const onEnd = (ev) => { if (ev.target === stageEl && ev.animationName === 'zw-page-enter') cleanup(); };
    stageEl.addEventListener('animationend', onEnd);
    setTimeout(cleanup, 420);
  }
  function tabHasCachedData(tab) {
    if (tab === 'recovery') return store.receipts !== null && store.failedReceipts !== null && store.tasks !== null;
    if (tab === 'jobs') return store.jobs !== null;
    if (tab === 'memory') return store.mem.groups !== null;
    if (tab === 'settings') return !!(store.settings && store.settingsForm);
    if (tab === 'appearance') return !!appearance.engine;
    if (tab === 'logs') return store.logsMode === 'events' ? !!store.eventsData : !!store.logsData;
    if (tab === 'audit') return !!store.auditData;
    if (tab === 'migrate') return !!store.migrateData;
    if (tab === 'backups') return store.backups !== null;
    if (tab === 'ambient') return !!store.ambientData;
    if (tab === 'oai') return !!store.oaiData;
    return true;
  }
  function tabHasLoader(tab) {
    return ['recovery','jobs','memory','settings','appearance','logs','audit','migrate','backups','ambient','oai'].includes(tab);
  }
  function scrollToSectionInstant(selector, focus = true) {
    const target = selector && document.querySelector(selector);
    if (!target) return false;
    const bar = $('#topbar');
    const offset = Math.max(72, (bar ? bar.getBoundingClientRect().height : 72) + 12);
    const top = Math.max(0, window.scrollY + target.getBoundingClientRect().top - offset);
    try { window.scrollTo({ top, behavior: 'auto' }); } catch { window.scrollTo(0, top); }
    if (bar) bar.toggleAttribute('data-scrolled', window.scrollY > 10);
    if (focus) { const focusEl = target.querySelector('h2') || target; try { focusEl.focus({ preventScroll: true }); } catch {} }
    return true;
  }
  function scheduleRecoveryPrefetch() {
    const d = store.data;
    if (!d || store.tab === 'recovery' || store.recoveryPrefetching) return;
    const summary = d.receipts_summary || {};
    if (Number(summary.failed || 0) + Number(summary.unresolved || 0) <= 0) return;
    if (store.failedReceipts !== null && store.receipts !== null) return;
    store.recoveryPrefetching = true;
    const run = () => {
      loadRecoveryData().catch(() => {}).finally(() => {
        store.recoveryPrefetching = false;
        if (store.tab === 'recovery') render(false);
      });
    };
    if (typeof requestIdleCallback === 'function') requestIdleCallback(run, { timeout: 600 });
    else setTimeout(run, 160);
  }
  async function preloadTabData(tab) {
    try {
      if (tab === 'recovery') { store.tasksExpanded = false; await loadRecoveryData(); }
      else if (tab === 'jobs') await loadJobsData();
      else if (tab === 'memory') await loadMemory(false);
      else if (tab === 'settings') await loadSettings(false);
      else if (tab === 'appearance') { try { await appearance.load(); } catch {} store.dataRev += 1; }
      else if (tab === 'logs') { if (store.logsMode === 'events') await loadEvents(); else await loadLogs(); }
      else if (tab === 'audit') await loadAudit();
      else if (tab === 'migrate') await loadMigrate(false);
      else if (tab === 'backups') await loadBackups();
      else if (tab === 'ambient') await loadAmbient(false);
      else if (tab === 'oai') await loadOai();
    } catch (e) { console.warn('console tab preload failed', tab, e); }
  }

  const PAGE_CACHE_TABS = new Set(['home', 'installed', 'available', 'config', 'updates']);
  const PAGE_CACHE_LIMIT = 5;
  function cachePageNode(tab, node, sig) {
    if (!node || !node.classList || !node.classList.contains('page') || !PAGE_CACHE_TABS.has(tab)) return;
    if (!sig || sig.startsWith('issue:') || sig.startsWith('none:')) return;
    if (store.pageCache.has(tab)) store.pageCache.delete(tab);
    store.pageCache.set(tab, { node, sig });
    while (store.pageCache.size > PAGE_CACHE_LIMIT) store.pageCache.delete(store.pageCache.keys().next().value);
  }
  function takeCachedPage(tab, sig) {
    const hit = store.pageCache.get(tab);
    if (!hit) return null;
    if (hit.sig !== sig) { store.pageCache.delete(tab); return null; }
    store.pageCache.delete(tab);
    return hit.node;
  }
  let homePrewarmPending = false;
  function buildHomeCacheNow() {
    if (!store.data || !store.booted || navPreload > 0 || store.tab === 'home' || store.query.trim() || store.pageCache.has('home')) return false;
    if (document.body.dataset.boot !== 'ready' || !$('#content .page')) return false;
    const prevTab = store.tab;
    try {
      store.tab = 'home';
      const sig = contentSignature();
      if (!store.pageCache.has('home')) {
        const tpl = document.createElement('template');
        tpl.innerHTML = workspace.renderHome();
        const node = tpl.content.firstElementChild;
        if (node) cachePageNode('home', node, sig);
      }
      return store.pageCache.has('home');
    } catch { return false; }
    finally { store.tab = prevTab; }
  }
  function scheduleHomePrewarm() {
    if (homePrewarmPending || !store.data || !store.booted || store.tab === 'home' || store.query.trim() || store.pageCache.has('home')) return;
    homePrewarmPending = true;
    const run = () => {
      homePrewarmPending = false;
      buildHomeCacheNow();
    };
    if (typeof requestIdleCallback === 'function') requestIdleCallback(run, { timeout: 320 });
    else setTimeout(run, 120);
  }
  // —— 6.9 折叠状态持久化 + 恢复/任务页 keyed DOM morph ——
  // 后台轮询更新数据时不再整页重建：保留 <details> 节点、焦点、文本选择与滚动位置，
  // 仅就地更新变化的属性/文本；折叠展开状态跨重绘与跨页面记住。
  function collectOpenDetails(rootEl) {
    if (!rootEl || !rootEl.querySelectorAll) return;
    rootEl.querySelectorAll('details[data-dkey]').forEach((d) => {
      const key = d.dataset.dkey;
      if (!key) return;
      if (d.open) store.openDetails.add(key); else store.openDetails.delete(key);
    });
  }
  function morphAttrs(oldEl, newEl) {
    const next = new Set(newEl.getAttributeNames());
    for (const name of oldEl.getAttributeNames()) if (!next.has(name)) oldEl.removeAttribute(name);
    for (const name of next) {
      const val = newEl.getAttribute(name);
      if (oldEl.getAttribute(name) !== val) oldEl.setAttribute(name, val);
    }
  }
  function morphChildren(oldParent, newParent) {
    const oldKids = Array.from(oldParent.childNodes);
    const newKids = Array.from(newParent.childNodes);
    const keyed = new Map();
    for (const node of oldKids) {
      if (node.nodeType !== 1) continue;
      const key = node.getAttribute('data-mkey');
      if (key && !keyed.has(key)) keyed.set(key, node);
    }
    const isCompat = (o, n) => !!o && o.nodeType === n.nodeType && (n.nodeType !== 1 || o.tagName === n.tagName);
    const used = new Set();
    const desired = [];
    for (let i = 0; i < newKids.length; i++) {
      const fresh = newKids[i];
      let pick = null;
      const hasKey = fresh.nodeType === 1 && !!fresh.getAttribute('data-mkey');
      if (hasKey) {
        pick = keyed.get(fresh.getAttribute('data-mkey')) || null;
      } else {
        for (let j = i; j < oldKids.length; j++) {
          const old = oldKids[j];
          if (used.has(old)) continue;
          if (old.nodeType === 1 && old.getAttribute('data-mkey')) continue;
          if (isCompat(old, fresh)) { pick = old; break; }
        }
      }
      if (pick && !used.has(pick) && isCompat(pick, fresh)) {
        used.add(pick);
        morphNode(pick, fresh);
        desired.push(pick);
      } else {
        desired.push(fresh);
      }
    }
    for (const old of oldKids) {
      if (!used.has(old) && old.parentNode === oldParent) oldParent.removeChild(old);
    }
    for (let i = 0; i < desired.length; i++) {
      const node = desired[i];
      const cur = oldParent.childNodes[i] || null;
      if (cur !== node) oldParent.insertBefore(node, cur);
    }
    while (oldParent.childNodes.length > desired.length) oldParent.removeChild(oldParent.lastChild);
  }
  function morphNode(oldNode, newNode) {
    if (oldNode.nodeType !== newNode.nodeType) return false;
    if (oldNode.nodeType === 3 || oldNode.nodeType === 8) {
      if (oldNode.nodeValue !== newNode.nodeValue) oldNode.nodeValue = newNode.nodeValue;
      return true;
    }
    if (oldNode.nodeType !== 1) return true;
    if (oldNode.tagName !== newNode.tagName) return false;
    morphAttrs(oldNode, newNode);
    morphChildren(oldNode, newNode);
    return true;
  }
  const MORPH_TABS = new Set(['recovery', 'jobs']);
  function render(force = false, opts = {}) {
    if (navPreload > 0 && !opts.navCommit) return false;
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
    const reuseNode = opts.reuse && tabChanged ? takeCachedPage(store.tab, sig) : null;
    if (tabChanged && store.lastTab && store.lastSig) cachePageNode(store.lastTab, content.firstElementChild, store.lastSig);
    content.classList.remove('quiet');
    if (reuseNode) {
      content.replaceChildren(reuseNode);
    } else {
      const oldRoot = content.firstElementChild;
      const morphable = sameTab && MORPH_TABS.has(store.tab) && oldRoot && oldRoot.classList.contains('page');
      if (morphable) collectOpenDetails(content);
      const html = store.tab === 'home' ? workspace.renderHome() : store.tab === 'installed' ? renderInstalled() : store.tab === 'memory' ? renderMemory() : store.tab === 'available' ? renderAvailable() : store.tab === 'updates' ? renderUpdates() : store.tab === 'jobs' ? renderJobs() : store.tab === 'recovery' ? renderRecovery() : store.tab === 'config' ? renderConfig() : store.tab === 'settings' ? renderSettings() : store.tab === 'appearance' ? renderAppearance() : store.tab === 'logs' ? renderLogs() : store.tab === 'audit' ? renderAudit() : store.tab === 'migrate' ? renderMigrate() : store.tab === 'backups' ? renderBackups() : store.tab === 'ambient' ? renderAmbient() : store.tab === 'oai' ? renderOai() : renderRecovery();
      let morphed = false;
      if (morphable) {
        const tpl = document.createElement('template');
        tpl.innerHTML = html;
        const fresh = tpl.content.firstElementChild;
        if (fresh && fresh.classList && fresh.classList.contains('page') && fresh.tagName === oldRoot.tagName) {
          try { morphed = morphNode(oldRoot, fresh); }
          catch (err) { console.warn('console morph fallback', err); morphed = false; }
        }
      }
      if (!morphed) content.innerHTML = html;
    }
    updateTopbarTitle();
    if (store.tab === 'logs') {
      if (store.logsMode === 'events') updateEventView({ reset: true });
      else updateLogView({ reset: true });
      requestAnimationFrame(() => updateLogJumpPill());
    }
    store.lastSig = sig; store.lastTab = store.tab; store.renderCount += 1;
    updateNavActive();
    if (store.tab === 'recovery') updateVolatile();
    const searchRow = document.querySelector('.search-row');
    const searchLabels = { home:'搜索功能、设置或指令', installed:'搜索已安装的功能', available:'搜索新功能', config:'搜索功能、设置项或说明', updates:'搜索可更新的功能' };
    if (searchRow) searchRow.hidden = !searchLabels[store.tab];
    const searchInput = $('#search');
    if (searchInput && !searchRow.hidden) {
      searchInput.placeholder = searchLabels[store.tab];
      searchInput.setAttribute('aria-label', searchInput.placeholder);
      if (searchInput.value !== store.query) searchInput.value = store.query;
    }
    if (sameTab && scrollY && Math.abs(window.scrollY - scrollY) > 1) window.scrollTo(0, scrollY);
    if (focusSel) { const el = content.querySelector(focusSel); if (el) { try { el.focus({ preventScroll: true }); } catch {} } }
    if (store.tab !== 'home') scheduleHomePrewarm();
    return true;
  }
  function renderIfChanged() {
    if (['settings', 'appearance', 'logs', 'audit', 'migrate', 'backups', 'ambient', 'oai', 'memory'].includes(store.tab)) return false;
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

  function openCatalogDetail(id, fromPop = false) {
    if (!store.data?.catalog?.some(e => e.id === id)) return;
    store.sheet = { type: 'catalog', id };
    store._sheetFresh = true;
    renderSheet(); showSheet();
    if (!fromPop) proSyncUrl({}, true);
  }

  async function fetchState() {
    const url = token ? ('/api/state?t=' + encodeURIComponent(token)) : '/api/state';
    const headers = {};
    if (store.stateEtag && store.data) headers['If-None-Match'] = store.stateEtag;
    const res = await fetch(url, { method: 'GET', headers });
    if (res.status === 304) return { notModified: true, data: store.data };
    const text = await res.text();
    if (!res.ok) throw new Error(text || ('HTTP ' + res.status));
    store.stateEtag = res.headers.get('ETag') || '';
    return { notModified: false, data: JSON.parse(text) };
  }
  function refresh(quiet = false, initial = false) {
    const run = (store.refreshQueue || Promise.resolve()).catch(() => {}).then(() => doRefresh(quiet, initial));
    store.refreshQueue = run.catch(() => {});
    return run;
  }
  async function doRefresh(quiet = false, initial = false) {
    store.stateFetching = true;
    try {
      let data, notModified = false;
      try {
        const r = await fetchState();
        data = r.data; notModified = r.notModified;
      } catch (e) {
        store.stateEtag = '';
        const raw = String((e && e.message) || String(e));
        const unauth = /unauthorized/i.test(raw) || /HTTP 401/.test(raw);
        const reason = raw.includes('Failed to fetch') ? '无法访问宿主（离线时保留上次内容）' : (unauth ? '口令缺失或已过期' : raw.slice(0, 90));
        store.connError = reason; store.connUnauthorized = unauth;
        setConnState('error');
        if (quiet && store.data) {
          setHostStatus('连接中断 · 自动重试中');
          return;
        }
        setHostStatus(unauth ? '需要访问口令' : '连接失败：' + reason);
        if (!store.data) renderConnectionIssue();
        if (!quiet && !initial) toast('连接宿主失败：' + reason, true);
        if (!initial) throw e;
        return;
      }
      document.body.dataset.boot = 'ready';
      store.connError = ''; store.connUnauthorized = false;
      if (notModified) {
        store.booted = true;
        try {
          if (!store.sheet && store.tab === 'recovery') {
            await loadRecoveryData();
            if (!store.sheet && store.tab === 'recovery') { renderIfChanged(); updateVolatile(); }
          } else if (!store.sheet) {
            updateVolatile();
          }
        } catch {}
        return data;
      }
      store.data = data; store.booted = true;
      try {
        renderTopStatus(); updateBadges(); refreshAccountStatus();
        if (!store.sheet && store.tab === 'recovery') await loadRecoveryData();
        if (!store.sheet && store.tab === 'jobs') await loadJobsData();
        if (!store.sheet) { renderIfChanged(); updateVolatile(); }
        else if (store.sheet.type === 'catalog') renderSheet();
        scheduleRecoveryPrefetch();
        if (!store.deepOpened) {
          store.deepOpened = true;
          if (FORM_TABS.includes(store.tab)) await enterTab(store.tab, { fromPop: true });
          if (params.get('plugin') || params.get('view') || params.get('catalog')) await proApplyUrlState();
        }
      } catch (err) {
        console.error('console render error', err);
        toast('界面渲染出错：' + String((err && err.message) || err).slice(0, 70), true);
      }
      return data;
    } finally {
      store.stateFetching = false;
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
    if (action === 'toggle-auto') return;
    try {
      if (action === 'pick-package') {
        const input = $('#file-install'); if (input) input.click();
      } else if (action === 'settings-tab') {
        setSettingsTab(el.dataset.stab || 'general');
      } else if (action === 'settings-refresh') {
        if (settingsDirty() && !(await confirmDialog({ title: '重新读取设置？', body: '尚未保存的修改会被清除。', confirmLabel: '重新读取', cancelLabel: '继续编辑', danger: true }))) return;
        await loadSettings(false, true);
      } else if (action === 'reset-settings-form') {
        buildSettingsForm(); store.settingsBackup = null; render(true); toast('已撤销未保存的修改');
      } else if (action === 'prefix-add') {
        prefixAdd($('#sf-prefix-input') ? $('#sf-prefix-input').value : '');
      } else if (action === 'prefix-add-one') {
        prefixAdd(el.dataset.prefix || '');
      } else if (action === 'prefix-remove') {
        prefixRemove(el.dataset.prefix || '');
      } else if (action === 'prefix-primary') {
        prefixMakePrimary(el.dataset.prefix || '');
      } else if (action === 'save-settings') {
        await saveSettings();
      } else if (action === 'theme-set') {
        themePreview = ''; await appearance.set({ mode: el.dataset.theme === 'light' || el.dataset.theme === 'dark' ? el.dataset.theme : 'system' }); if (store.tab === 'settings' || store.tab === 'appearance') render(true);
      } else if (action === 'font-scale') {
        await applyFontScale(el.dataset.scale || 'standard'); if (store.tab === 'settings') render(true); toast('字号已切换');
      } else if (action === 'go-appearance') {
        await enterTab('appearance');
      } else if (action === 'appearance-reset') {
        appearance.picked = []; await appearance.set({ ...THEME_DEFAULT }); await appearance.setScale(1); await appearance.setReading({ line: 'standard', width: 'standard' }); if (store.tab === 'appearance') render(true); toast('外观已恢复默认');
      } else if (action === 'clear-channel') {
        const feat = el.dataset.feature || '';
        if (feat && store.settingsForm && store.settingsForm.channels[feat]) {
          settingsField('channels.' + feat + '.white', ''); settingsField('channels.' + feat + '.black', '');
          updateScopeEditorDom('', feat, 'white'); updateScopeEditorDom('', feat, 'black');
        }
      } else if (action === 'scope-clear-list') {
        const kind = el.dataset.kind || '', feat = el.dataset.feature || '', side = el.dataset.side || '';
        const path = scopePathOf(kind, feat, side);
        settingsField(path, '');
        updateScopeEditorDom(kind, feat, side);
      } else if (action === 'scope-remove') {
        const kind = el.dataset.kind || '', feat = el.dataset.feature || '', side = el.dataset.side || '';
        const raw = el.dataset.raw || '';
        const path = scopePathOf(kind, feat, side);
        const cur = scopeListOf(kind, feat, side);
        const next = cur.filter((x) => x !== raw);
        settingsField(path, next.join('\n'));
        updateScopeEditorDom(kind, feat, side);
      } else if (action === 'scope-quick') {
        store.scopeQuick = el.dataset.quick || 'all';
        document.querySelectorAll('.scope-quick-btn').forEach((b) => { const on = (b.dataset.quick || 'all') === store.scopeQuick; b.classList.toggle('active', on); b.setAttribute('aria-pressed', String(on)); });
        applyScopeFilter();
      } else if (action === 'reconnect-bots') {
        setBusy(1); try { await api('/api/settings', { method: 'POST', body: { reconnect: true } }); toast('正在重连已保存的账号'); await refresh(true); } finally { setBusy(-1); }
      } else if (action === 'add-bot') {
        if (!store.settingsForm) return;
        const bots = store.settingsForm.bots;
        bots.push(newAccount(bots));
        render(true);
        const input = $('#bot-url-' + (bots.length - 1));
        input?.focus({ preventScroll: true }); input?.scrollIntoView({ block: 'center' });
      } else if (action === 'clear-bot-token') {
        const idx = Number(el.dataset.idx);
        const bot = store.settingsForm && store.settingsForm.bots && store.settingsForm.bots[idx];
        if (!bot) return;
        bot.token = ''; bot.token_set = false; bot.token_clear = true;
        render(true);
        toast('保存后将改用模块当前令牌');
      } else if (action === 'remove-bot') {
        const idx = Number(el.dataset.idx); if (!store.settingsForm || !store.settingsForm.bots[idx]) return;
        if (!(await confirmDialog({ title: '移除账号？', body: '移除 ' + store.settingsForm.bots[idx].id + ' 后，保存设置才会断开连接。', confirmLabel: '移除', danger: true }))) return;
        store.settingsForm.bots.splice(idx, 1); render(true);
      } else if (action === 'go-backups') { await enterTab('backups'); }
      else if (action === 'mem-toggle') { await memoryToggleContext(el.dataset.id); }
      else if (action === 'mem-more') { memoryLoadMore(); }
      else if (action === 'mem-clear') { memoryClearQuery(); }
      else if (action === 'mem-clear-filters') { memoryClearFilters(); }
      else if (action === 'mem-retry-ctx') { memoryRetryContext(el.dataset.id); }
      else if (action === 'mem-retry') { if (store.mem.facetsError) await loadMemory(true); else memoryFetchSearch(0, false); }
      else if (action === 'jump') {
        if (el.dataset.part) store.settingsTab = el.dataset.part;
        await enterTab(el.dataset.to);
      } else if (action === 'more-results') { store.homeLimit = (store.homeLimit || 10) + 20; render(true); }
      else if (action === 'find-command') { await openHelp({ query: el.dataset.command }); }
      else if (action === 'go-failed') { await enterTab('recovery', { section: '#failed-section' }); }
      else if (action === 'go-unresolved') { await enterTab('recovery', { section: '#unresolved-section' }); }
      else if (action === 'scroll-failed') { scrollToRecoverySection('#failed-section'); }
      else if (action === 'scroll-unresolved') { scrollToRecoverySection('#unresolved-section'); }
      else if (action === 'failed-filter') { store.failFilter = el.dataset.key || 'all'; render(true); }
      else if (action === 'go-migrate') { await enterTab('migrate'); }
      else if (action === 'go-logs') { await enterTab('logs'); }
      else if (action === 'go-settings') { await enterTab('settings'); }
      else if (action === 'section-filter') { store.sectionFilter = el.dataset.section || 'all'; if (['installed', 'available'].includes(store.tab)) updateLibraryView(); else render(true); }
      else if (action === 'quick-filter') { store.quickFilter = el.dataset.quick || 'all'; if (['installed', 'available'].includes(store.tab)) updateLibraryView(); else render(true); }
      else if (action === 'clear-filters') { store.sectionFilter = 'all'; store.quickFilter = 'all'; store.query = ''; const si = $('#search'); if (si) si.value = ''; if (['installed', 'available'].includes(store.tab)) updateLibraryView(); else render(true); }
      else if (action === 'open-plugin-config') { openPlugin(el.dataset.id, true); }
      else if (action === 'enable-plugin') {
        setBusy(1);
        try {
          await api('/api/plugins/' + encodeURIComponent(el.dataset.id) + '/enable', { method: 'POST', body: { enabled: true } });
          toast('已重新启用');
          await refresh(true);
          if (store.sheet) renderSheet();
        } finally { setBusy(-1); }
      }
      else if (action === 'update-console') {
        if (!(await confirmDialog({ title: '更新控制台页面？', body: '会下载新的页面资源并校验签名，确认无误后热替换；不需要重启机器人，完成后页面会自动刷新。', confirmLabel: '立即更新' }))) return;
        setBusy(1);
        try {
          const res = await api('/api/update/console', { method: 'POST', body: {} });
          const rep = (res && res.report) || {};
          if (rep.updated) { toast('控制台页面已更新到 v' + (rep.version || '') + '，正在刷新…'); setTimeout(() => location.reload(), 900); }
          else toast('控制台页面已是最新版本');
          await refresh(true);
        } catch (err) { toast('更新失败：' + (err.message || err), true); }
        finally { setBusy(-1); }
      }
      else if (action === 'update-core') {
        if (!(await confirmDialog({ title: '下载并安全重启？', body: '会整包下载新的宿主核心，校验签名、哈希与文件完整性后原子替换程序，然后安全重启并自动做健康核验；如果新版本连续启动失败会自动回退到当前版本。', confirmLabel: '下载并重启' }))) return;
        setBusy(1);
        try {
          const res = await api('/api/update/core', { method: 'POST', body: {} });
          const rep = (res && res.report) || {};
          if (rep.updated) toast(rep.restarting ? ('核心更新已就绪，正在重启到 v' + (rep.version || '')) : ('核心 v' + (rep.version || '') + ' 已下载，手动重启知微后生效'));
          else toast('宿主核心已是最新版本');
          await refresh(true);
        } catch (err) { toast('核心更新失败：' + (err.message || err), true); }
        finally { setBusy(-1); }
      }
      else if (action === 'update-core-rollback') {
        if (!(await confirmDialog({ title: '回退到上一版本？', body: '会换回上一个核心程序并重启知微；现有配置与数据不受影响。', confirmLabel: '回退并重启' }))) return;
        setBusy(1);
        try {
          const res = await api('/api/update/core/rollback', { method: 'POST', body: {} });
          const rep = (res && res.report) || {};
          toast(rep.restarting ? '正在回退到上一版本并重启…' : '已换回上一版本，手动重启知微后生效');
          await refresh(true);
        } catch (err) { toast('回退失败：' + (err.message || err), true); }
        finally { setBusy(-1); }
      }
      else if (action === 'logs-mode') { await switchLogsMode(el.dataset.mode || 'system'); }
      else if (action === 'logs-refresh') { if (store.logsMode === 'events') await loadEvents(false); else await loadLogs(false); }
      else if (action === 'logs-jump-latest') { const mode = store.logsMode === 'events' ? 'events' : 'log'; setLogFollow(mode, true, { user: true }); if (store.logsMode === 'events') updateEventView(); else updateLogView(); scrollLogToNewest(true); updateLogJumpPill(); }
      else if (action === 'event-filter') { store.eventsFilter = el.dataset.filter || 'all'; store.eventRenderLimit = 200; document.querySelectorAll('.event-chip').forEach((b) => { const on = (b.dataset.filter || 'all') === store.eventsFilter; b.classList.toggle('active', on); b.setAttribute('aria-pressed', String(on)); }); updateEventView({ reset: true }); }
      else if (action === 'events-more') { store.eventRenderLimit = Math.min(1200, (Number(store.eventRenderLimit) || 200) + 200); updateEventView({ reset: true }); }
      else if (action === 'logs-copy') {
        if (store.logsMode === 'events') {
          const text = eventCopyText();
          if (navigator.clipboard) { await navigator.clipboard.writeText(text); toast('已复制 ' + filteredEvents().length + ' 条消息与事件'); } else toast('当前环境不支持剪贴板', true);
        } else {
          const text = filteredLogs().map((e) => '[' + (e.level || 'info') + '] [' + (e.file || '') + '] ' + (e.text || '')).join('\n');
          if (navigator.clipboard) { await navigator.clipboard.writeText(text); toast('已复制 ' + filteredLogs().length + ' 行日志'); } else toast('当前环境不支持剪贴板', true);
        }
      } else if (action === 'logs-export') {
        const isEvents = store.logsMode === 'events';
        const text = isEvents ? eventCopyText() : filteredLogs().map((e) => '[' + (e.level || 'info') + '] [' + (e.file || '') + '] ' + (e.text || '')).join('\n');
        const count = isEvents ? filteredEvents().length : filteredLogs().length;
        const url = URL.createObjectURL(new Blob([text + '\n'], { type: 'text/plain;charset=utf-8' }));
        const a = document.createElement('a'); a.href = url; a.download = (isEvents ? 'acumen-events-' : 'acumen-logs-') + new Date().toISOString().replace(/[:.]/g, '-') + '.txt'; a.click();
        setTimeout(() => URL.revokeObjectURL(url), 1000); toast('已导出 ' + count + (isEvents ? ' 条消息与事件' : ' 行日志'));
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
      } else if (action === 'tasks-toggle') { store.tasksExpanded = !store.tasksExpanded; render(true); }
      else if (action === 'jobs-filter') { store.jobsFilter = el.dataset.filter || 'all'; store.jobsLimit = JOB_PAGE_SIZE; render(true); }
      else if (action === 'jobs-more') {
        const list = document.querySelector('#content .job-list');
        if (!list) return;
        const matched = jobsFiltered();
        const cur = Math.max(JOB_PAGE_SIZE, Number(store.jobsLimit) || JOB_PAGE_SIZE);
        const next = Math.min(matched.length, cur + JOB_PAGE_SIZE);
        if (next > cur) {
          list.insertAdjacentHTML('beforeend', matched.slice(cur, next).map(jobCardHtml).join(''));
          store.jobsLimit = next;
          const meta = document.querySelector('#content [data-jobs-count]');
          const activeN = Number((store.jobsSummary && store.jobsSummary.counts && (Number(store.jobsSummary.counts.queued || 0) + Number(store.jobsSummary.counts.running || 0))) || 0);
          if (meta) meta.textContent = '显示 ' + next + ' / 共 ' + matched.length + ' 条 · 进行中 ' + activeN;
          const moreWrap = document.querySelector('#content [data-jobs-more]');
          const remaining = matched.length - next;
          if (moreWrap) {
            if (remaining > 0) moreWrap.innerHTML = '<button type="button" class="tonal-btn outline" data-action="jobs-more">再显示 ' + Math.min(JOB_PAGE_SIZE, remaining) + ' 条<span>剩余 ' + remaining + ' 条</span></button>';
            else moreWrap.remove();
          }
          store.lastSig = contentSignature();
        }
      }
      else if (action === 'jobs-refresh') { setBusy(1); await loadJobsData(); render(true); setBusy(-1); }
      else if (action === 'job-cancel') { setBusy(1); try { await api('/api/jobs/' + encodeURIComponent(el.dataset.id) + '/cancel', { method: 'POST', body: {} }); toast('任务已取消，过期结果将被丢弃'); await loadJobsData(); await refresh(true); } finally { setBusy(-1); } }
      else if (action === 'job-retry') { setBusy(1); try { await api('/api/jobs/' + encodeURIComponent(el.dataset.id) + '/retry', { method: 'POST', body: {} }); toast('任务已重新排队'); await loadJobsData(); await refresh(true); } finally { setBusy(-1); } }
      else if (action === 'open-plugin') openPlugin(el.dataset.id, !!el.dataset.field, { field: el.dataset.field });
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
        const rp = (res && res.report) || {}; toast('检查完成：' + (rp.packages || []).length + ' 个插件版本可查看' + (rp.console ? ' · 控制台 ' + rp.console.version : '') + (rp.core ? ' · 核心 ' + rp.core.version : ''));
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
      } else if (action === 'receipt-copy') {
        const find = (items) => items?.find((r) => r.receipt_id === el.dataset.id);
        const receipt = find(store.failedReceipts) || find(store.failedDismissed);
        if (!receipt) return toast('回执已更新，请刷新后再试', true);
        await proCopyText(receiptDiagnostic(receipt), el, '已复制诊断，分享前请检查敏感信息');
      } else if (action === 'receipt-reconcile' || action === 'receipt-retry') {
        setBusy(1);
        try {
          const res = await api('/api/receipts/' + encodeURIComponent(el.dataset.id) + '/reconcile', { method: 'POST', body: {} });
          const st = res.receipt && res.receipt.status;
          if (res.receipt) {
            store.receipts = (store.receipts || []).map((r) => r.receipt_id === res.receipt.receipt_id ? res.receipt : r).filter((r) => r.status === 'pending' || r.status === 'unknown');
            store.failedReceipts = (store.failedReceipts || []).map((r) => r.receipt_id === res.receipt.receipt_id ? res.receipt : r).filter((r) => r.status === 'failed');
            if (st === 'sent') store.receipts = (store.receipts || []).filter((r) => r.receipt_id !== res.receipt.receipt_id);
            render(true);
          }
          const label = receiptStatusLabel(st);
          store.lastReconcile = '结果：' + label;
          toast(st === 'sent' ? '已确认这条消息送达' : st === 'failed' ? '核对完成：仍未送达，可忽略或稍后重试' : st === 'unverified' ? '暂未查到，保持不提醒状态' : '暂未查到送达凭据，系统会继续自动核对');
          await loadRecoveryData(); await refresh(true);
        } catch (e) {
          toast('核对失败：' + (e.message || String(e)), true);
        } finally { setBusy(-1); }
      } else if (action === 'receipt-dismiss' || action === 'receipt-quiet') {
        setBusy(1);
        const rid = el.dataset.id || '';
        const beforeData = store.data && store.data.receipts_summary ? JSON.parse(JSON.stringify(store.data.receipts_summary)) : null;
        try {
          if (store.data && store.data.receipts_summary) {
            const rs = store.data.receipts_summary;
            if ((store.receipts || []).some((r) => r.receipt_id === rid)) rs.unresolved = Math.max(0, Number(rs.unresolved || 0) - 1);
            if ((store.failedReceipts || []).some((r) => r.receipt_id === rid)) rs.failed = Math.max(0, Number(rs.failed || 0) - 1);
          }
          store.receipts = (store.receipts || []).filter((r) => r.receipt_id !== rid);
          const rm = (store.failedReceipts || []).find((r) => r.receipt_id === rid);
          store.failedReceipts = (store.failedReceipts || []).filter((r) => r.receipt_id !== rid);
          store.unverifiedReceipts = (store.unverifiedReceipts || []).filter((r) => r.receipt_id !== rid);
          if (rm) store.failedDismissed = [Object.assign({}, rm, { dismissed_at: Date.now() })].concat(store.failedDismissed || []);
          updateBadges(); render(true);
          await api('/api/receipts/' + encodeURIComponent(rid) + '/dismiss', { method: 'POST', body: {} });
          toast('已收起这条记录，不再提醒');
          await loadRecoveryData(); await refresh(true);
        } catch (e) {
          if (store.data && beforeData) store.data.receipts_summary = beforeData;
          toast('操作失败：' + (e.message || String(e)), true);
          await loadRecoveryData().catch(() => {}); await refresh(true).catch(() => {});
        } finally { setBusy(-1); }
      } else if (action === 'dismiss-all-failed') {
        const ok = await confirmDialog({ title: '忽略全部失败回执？', body: '这些回执仍保留在「已忽略的历史失败」中可供查看，只是不再计入顶部告警；之后的新失败仍会照常提醒。', confirmLabel: '全部忽略' });
        if (!ok) return;
        setBusy(1);
        try {
          const res = await api('/api/receipts/dismiss-failed', { method: 'POST', body: {} });
          toast('已忽略 ' + (res.dismissed || 0) + ' 条历史失败回执');
          await loadRecoveryData(); await refresh(true);
        } catch (e) {
          toast('操作失败：' + (e.message || String(e)), true);
        } finally { setBusy(-1); }
      } else if (action === 'dismiss-all-scope') {
        const scope = el.dataset.scope || 'all';
        const ok = await confirmDialog({
          title: scope === 'pending' ? '不再提醒这些核对中的消息？' : '收起全部提醒？',
          body: '这些记录会保留在页面下方的历史折叠区里，只是不再显示红色/核对提醒；之后新的发送问题仍会正常提醒，消息内容不受影响。',
          confirmLabel: '不再提醒',
        });
        if (!ok) return;
        setBusy(1);
        try {
          const res = await api('/api/receipts/dismiss-all', { method: 'POST', body: { scope } });
          toast('已收起 ' + (res.dismissed || 0) + ' 条记录，不再提醒');
          await loadRecoveryData(); await refresh(true);
        } catch (e) {
          toast('操作失败：' + (e.message || String(e)), true);
        } finally { setBusy(-1); }
      } else if (action === 'retry-connection') {
        setBusy(1);
        try { await refresh(false, true); toast('已重新连接宿主'); } finally { setBusy(-1); }
      } else if (action === 'reconcile-all') {
        setBusy(1);
        store.receiptBusy = 'all'; render(true);
        try {
          const res = await api('/api/reconcile', { method: 'POST', body: {} });
          const parts = [];
          if (res.sent) parts.push(res.sent + ' 条确认送达');
          if (res.pending) parts.push(res.pending + ' 条继续自动核对');
          if (res.failed) parts.push(res.failed + ' 条未送达');
          if (res.unverified) parts.push(res.unverified + ' 条已停止核对');
          store.lastReconcile = '共核对 ' + ((res && res.checked) || 0) + ' 条' + (parts.length ? '（' + parts.join('，') + '）' : '');
          toast('核对完成：' + (parts.length ? parts.join('，') : '当前没有核对中的记录'));
          await loadRecoveryData(); await refresh(true);
        } catch (e) {
          toast('核对失败：' + (e.message || String(e)), true);
        } finally {
          store.receiptBusy = '';
          setBusy(-1);
          render(true);
        }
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
      } else if (action === 'sticker-open') {
        const id = Number(el.dataset.id);
        const list = (store.ambientData && store.ambientData.stickers) || [];
        const sticker = list.find((s) => Number(s.id) === id);
        if (!sticker) { toast('这张表情已经不在库里了', true); return; }
        store.sheet = { type: 'sticker', id, sticker };
        renderSheet(); showSheet();
      } else if (action === 'sticker-autotag') {
        if (store.stickerBusy) return;
        store.stickerBusy = 'autotag';
        render(true);
        try {
          const res = await api('/api/plugins/ambient/panel/ambient_console/action/sticker_autotag', { method: 'POST', body: { params: { pending: 2 } } });
          const br = (res && res.result) || res || {};
          const tagged = Number(br.tagged || 0); const pending = Number(br.pending || 0);
          store.stickerBusy = '';
          await loadAmbient(true); render(true);
          if (tagged > 0) toast('已用视觉补全 ' + tagged + ' 张表情标签' + (pending > tagged ? '，还有 ' + (pending - tagged) + ' 张待补' : ''));
          else if (pending === 0) toast('表情标签都是最新的');
          else toast('这次没有生成新标签，可能今日视觉额度已用完或模型暂不可用', true);
        } catch (err) { store.stickerBusy = ''; render(true); toast(err.message || String(err), true); }
      } else if (action === 'sticker-upload') {
        const input = document.querySelector('.sticker-file'); if (input) input.click();
      } else if (action === 'sticker-save-label') {
        const id = el.dataset.id;
        const input = $('#sticker-label-edit');
        const label = input ? input.value.trim() : '';
        if (!label) { toast('标签不能为空', true); if (input) input.focus({ preventScroll: true }); return; }
        store.stickerBusy = 'detail-' + id;
        renderSheet();
        try {
          const res = await api('/api/social/stickers/' + encodeURIComponent(id), { method: 'PATCH', body: { label } });
          if (store.ambientData && Array.isArray(store.ambientData.stickers)) {
            const hit = store.ambientData.stickers.find((s) => String(s.id) === String(id));
            if (hit && res && res.sticker) Object.assign(hit, res.sticker);
          }
          store.stickerBusy = '';
          hideSheet();
          await loadAmbient(true);
          render(true);
          toast('标签已保存');
        } catch (err) { store.stickerBusy = ''; renderSheet(); toast(err.message || String(err), true); }
      } else if (action === 'sticker-delete') {
        const id = el.dataset.id;
        const sticker = (store.sheet && store.sheet.sticker) || {};
        if (!(await confirmDialog({ title: '删除这张表情？', body: '「' + (sticker.label || ('#' + id)) + '」将从共享表情库移除，oai 与 ambient 以后都取不到它。', confirmLabel: '删除', danger: true }))) return;
        store.stickerBusy = 'detail-' + id;
        renderSheet();
        try {
          await api('/api/social/stickers/' + encodeURIComponent(id), { method: 'DELETE' });
          store.stickerBusy = '';
          hideSheet();
          await loadAmbient(true);
          render(true);
          toast('表情已删除');
        } catch (err) { store.stickerBusy = ''; renderSheet(); toast(err.message || String(err), true); }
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
      } else if (action === 'refresh-state') {
        await refreshNow();
      } else if (action === 'logs-copy') {
        const text = $('#log-panel') ? $('#log-panel').textContent : '';
        if (navigator.clipboard) { await navigator.clipboard.writeText(text); toast('日志已复制'); } else toast('当前环境不支持剪贴板', true);
      }
    } catch (err) { toast(err.message || String(err), true); }
  });
  document.addEventListener('toggle', (e) => {
    const t = e.target;
    if (t && t.nodeType === 1 && t.tagName === 'DETAILS') {
      const key = t.dataset ? (t.dataset.dkey || '') : '';
      if (key) { if (t.open) store.openDetails.add(key); else store.openDetails.delete(key); }
      if (t.classList.contains('appearance-more')) store.appearanceMoreOpen = t.open;
      const hist = t.dataset ? (t.dataset.history || '') : '';
      if (hist === 'failed') { store.failedDismissedOpen = t.open; if (t.open && !t.querySelector('.grid')) render(true); }
      if (hist === 'unverified') { store.unverifiedOpen = t.open; if (t.open && !t.querySelector('.grid')) render(true); }
      if (t.closest && t.closest('#sheet-body')) {
        const body = $('#sheet-body');
        if (body) { void body.offsetHeight; }
        if (PRO.cfgNav) proScheduleCfgNav(true);
      }
    }
    const d = e.target && e.target.closest ? e.target.closest('.appearance-more') : null;
    if (d) store.appearanceMoreOpen = d.open;
    const f = e.target && e.target.matches && e.target.matches('details.filter-options') ? e.target : null;
    if (f && f.open) {
      f.classList.add('just-opened');
      setTimeout(() => { if (f.isConnected) f.classList.remove('just-opened'); }, 280);
    } else if (f) f.classList.remove('just-opened');
  }, true);
  document.addEventListener('change', async (e) => {
    const stf = e.target.closest && e.target.closest('.sticker-file');
    if (stf) { const files = stf.files ? Array.from(stf.files) : []; stf.value = ''; uploadStickerFiles(files).catch((err) => toast(err.message || String(err), true)); return; }
    const gf = e.target.closest && e.target.closest('.gallery-file');
    if (gf) { const plugin = gf.dataset.plugin; const files = gf.files ? Array.from(gf.files) : []; gf.value = ''; uploadGalleryFiles(plugin, files).catch((err) => toast(err.message || String(err), true)); return; }
    const sfc = e.target.closest('[data-sf-check]');
    if (sfc) { settingsField(sfc.dataset.sfCheck, sfc.checked); return; }
    const sf = e.target.closest('[data-sf]');
    if (sf) { settingsField(sf.dataset.sf, sf.value); return; }
    if (e.target.id === 'plugin-sort') {
      const tab = e.target.dataset.sortTab || store.tab;
      if (store.sorts) store.sorts[tab] = e.target.value;
      if (['installed', 'available'].includes(store.tab)) updateLibraryView();
      else render(true);
      const next = document.getElementById('plugin-sort');
      if (next) { try { next.focus({ preventScroll: true }); } catch {} }
      return;
    }
    if (e.target.id === 'event-follow') { const on = e.target.checked; setLogFollow('events', on, { user: true }); if (on) scrollLogToNewest(true); return; }
    if (e.target.id === 'event-group') { store.eventsGroup = e.target.value; store.eventRenderLimit = 200; updateEventView({ reset: true }); return; }
    if (e.target.id === 'event-platform') { store.eventsPlatform = e.target.value; store.eventRenderLimit = 200; updateEventView({ reset: true }); return; }
    if (e.target.id === 'log-follow') { const on = e.target.checked; setLogFollow('log', on, { user: true }); if (on) scrollLogToNewest(true); return; }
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
        const wanted = actionEl.checked;
        const pkg = pluginForFeature(feature);
        actionEl.disabled = true;
        setBusy(1);
        try {
          await api('/api/plugins/' + encodeURIComponent(feature) + '/enable', { method: 'POST', body: { enabled: wanted } });
          toast(wanted ? ('已开启「' + ((pkg && pkg.display_name) || feature) + '」') : ('已关闭「' + ((pkg && pkg.display_name) || feature) + '」，配置与数据已保留'));
          await refresh(true);
          if (store.sheet && store.sheet.type === 'plugin') renderSheetPreserve();
        } catch (err) {
          actionEl.checked = !wanted;
          toast('切换失败：' + (err.message || err), true);
        } finally { actionEl.disabled = false; setBusy(-1); }
      }
      return;
    }
    const cfg = e.target.closest('[data-config]');
    if (cfg) updateDraft(cfg);
  });
  document.addEventListener('input', (e) => {
    const cfgSearch = e.target.closest && e.target.closest('[data-cfg-search]');
    if (cfgSearch) {
      if (!store.sheet || store.sheet.type !== 'plugin') return;
      store.cfgQuery = cfgSearch.value || '';
      proApplyConfigFilter(store.sheet.id);
      return;
    }
    const sf = e.target.closest('[data-sf]');
    if (sf) { settingsField(sf.dataset.sf, sf.type === 'checkbox' ? sf.checked : sf.value); return; }
    if (e.target.id === 'scope-search') { applyScopeFilter(); return; }
    if (e.target.id === 'sticker-search') {
      store.stickerQuery = e.target.value;
      const pos = e.target.selectionStart || e.target.value.length;
      render(true);
      const again = $('#sticker-search');
      if (again) { try { again.focus({ preventScroll: true }); again.setSelectionRange(pos, pos); } catch {} }
      return;
    }
    if (e.target.id === 'event-query') { store.eventsQuery = e.target.value; store.eventRenderLimit = 200; updateEventView({ reset: true }); return; }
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
  // 品牌标识：点击左上角图标/名称随时回到首页（已弹层先关弹层，已首页则回顶并给按下反馈）
  let homePulseTimer = 0;
  function pulseBrand(el) {
    const glyph = el && el.querySelector ? el.querySelector('.brand-glyph, .side-brand-glyph') : null;
    if (!glyph || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    if (glyph.classList.contains('home-pulse')) {
      glyph.classList.remove('home-pulse');
      void glyph.offsetWidth;
    }
    glyph.classList.add('home-pulse');
    clearTimeout(homePulseTimer);
    homePulseTimer = setTimeout(() => glyph.classList.remove('home-pulse'), 560);
  }
  async function goHome(el) {
    pulseBrand(el);
    if (store.tab !== 'home' || store.sheet) {
      await enterTab('home');
      if (store.tab === 'home' && !store.sheet) window.scrollTo({ top: 0, behavior: 'auto' });
      return;
    }
    window.scrollTo({ top: 0, behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
  }
  ['#brand-home', '#side-brand-home'].forEach((sel) => {
    const el = $(sel);
    if (!el) return;
    el.addEventListener('click', () => goHome(el));
    // 悬停/聚焦/触摸时提前构建首页快照，点击即可同步换页（不打断当前操作）。
    el.addEventListener('pointerenter', () => { if (store.tab !== 'home' && !store.sheet) buildHomeCacheNow(); });
    el.addEventListener('focus', () => { if (store.tab !== 'home' && !store.sheet && !document.body.classList.contains('gesture-drag')) buildHomeCacheNow(); });
    el.addEventListener('touchstart', () => { if (store.tab !== 'home' && !store.sheet) buildHomeCacheNow(); }, { passive: true });
  });
  // 导航
  document.querySelectorAll('.nav-item').forEach((btn) => {
    btn.addEventListener('click', () => {
      const tab = btn.dataset.tab;
      if (store.tab === tab) { window.scrollTo({ top: 0, behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' }); return; }
      enterTab(tab);
      window.scrollTo({ top: 0 });
    });
  });
  $('#search').addEventListener('input', (e) => {
    store.query = e.target.value;
    store.homeLimit = 10;
    if (['installed', 'available'].includes(store.tab)) updateLibraryView();
    else render(true);
  });
  $('#search').addEventListener('keydown', e => {
    if (e.isComposing || store.tab !== 'home') return;
    if (e.key === 'Enter' && store.query.trim()) $('.work-results .task-row')?.click();
    if (e.key === 'ArrowDown') { e.preventDefault(); $('.home-page .task-row')?.focus(); }
  });
  document.addEventListener('keydown', e => {
    if (store.sheet || store.confirmResolver || e.isComposing || !store.data) return;
    if (e.target.closest?.('input,textarea,select,[contenteditable]')) return;
    if (e.key !== '/' && !((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k')) return;
    e.preventDefault();
    const focus = () => { if (!$('.search-row').hidden) $('#search').focus(); };
    if ($('.search-row').hidden) enterTab('home').then(focus); else focus();
  });
  let themeVtRunning = false;
  function syncThemeToggle() {
    const btn = $('#btn-theme');
    if (!btn) return;
    const dark = root.dataset.theme === 'dark';
    btn.setAttribute('aria-pressed', String(dark));
    const label = dark ? '切换到浅色模式' : '切换到深色模式';
    if (btn.getAttribute('aria-label') !== label) btn.setAttribute('aria-label', label);
    if (btn.title !== label) btn.title = label;
  }
  // Magic UI Animated Theme Toggler 的百分比 clip-path 方案（#989）：所有坐标按视口百分比，
  // 避免 Chrome 在高 DPR / 非整数缩放下把首帧像素坐标缩错位；圆半径按规范归一化对角线换算。
  function themeTransitionClip(button) {
    const w = Math.max(1, window.innerWidth), h = Math.max(1, window.innerHeight);
    const rect = button.getBoundingClientRect();
    const x = Math.min(Math.max(rect.left + rect.width / 2, 0), w);
    const y = Math.min(Math.max(rect.top + rect.height / 2, 0), h);
    const maxRadius = Math.hypot(Math.max(x, w - x), Math.max(y, h - y));
    const xp = (x / w * 100).toFixed(3) + '%';
    const yp = (y / h * 100).toFixed(3) + '%';
    const ref = Math.hypot(w, h) / Math.SQRT2;
    const rp = (maxRadius / ref * 100).toFixed(3) + '%';
    return { from: 'circle(0% at ' + xp + ' ' + yp + ')', to: 'circle(' + rp + ' at ' + xp + ' ' + yp + ')' };
  }
  // Kokonut 日月形变：光点收拢成月牙、光线依次收束；用 WAAPI 从旧计算值过渡到新主题状态。
  function morphThemeIcon(toDark) {
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const rays = Array.from(document.querySelectorAll('#btn-theme .theme-ray'));
    const disc = document.querySelector('#btn-theme .theme-disc');
    const bite = document.querySelector('#btn-theme .theme-bite');
    const items = [];
    rays.forEach((el, i) => items.push({ el, kind: 'ray', i }));
    if (disc) items.push({ el: disc, kind: 'disc', i: 0 });
    if (bite) items.push({ el: bite, kind: 'bite', i: 0 });
    if (!items.length) return;
    const snap = items.map(({ el }) => { const cs = getComputedStyle(el); return { transform: cs.transform, opacity: cs.opacity }; });
    items.forEach((item, idx) => {
      const from = snap[idx];
      const isRay = item.kind === 'ray';
      const delay = isRay ? (toDark ? item.i * 18 : 80 + item.i * 20) : item.kind === 'bite' ? (toDark ? 60 : 0) : (toDark ? 40 : 0);
      const duration = item.kind === 'bite' ? 380 : isRay ? 260 : 360;
      try {
        item.el.animate([{ transform: from.transform, opacity: from.opacity }, {}], {
          duration, delay, easing: 'cubic-bezier(0.23, 1, 0.32, 1)', fill: 'backwards',
        });
      } catch {}
    });
  }
  function toggleTheme(button) {
    themePreview = '';
    if (themeVtRunning) return;
    const btn = button || $('#btn-theme');
    const next = root.dataset.theme === 'dark' ? 'light' : 'dark';
    const apply = () => {
      if (btn) morphThemeIcon(next === 'dark');
      appearance.setMode(next, { sync: true });
      syncThemeToggle();
      if ((store.tab === 'settings' || store.tab === 'appearance') && !store.sheet) render(true);
    };
    const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (!btn || reduced || typeof document.startViewTransition !== 'function' || window.innerWidth <= 0 || window.innerHeight <= 0) {
      apply();
      return;
    }
    const clip = themeTransitionClip(btn);
    const cleanup = () => {
      themeVtRunning = false;
      delete root.dataset.themeVt;
      root.style.removeProperty('--theme-vt-duration');
      root.style.removeProperty('--theme-vt-from');
    };
    root.dataset.themeVt = 'active';
    root.style.setProperty('--theme-vt-duration', '460ms');
    root.style.setProperty('--theme-vt-from', clip.from);
    themeVtRunning = true;
    let transition;
    try { transition = document.startViewTransition(apply); }
    catch { cleanup(); apply(); return; }
    if (transition.finished && typeof transition.finished.finally === 'function') transition.finished.finally(cleanup).catch(() => {});
    else cleanup();
    if (transition.ready && typeof transition.ready.then === 'function') {
      transition.ready.then(() => {
        if (!themeVtRunning) return;
        try {
          root.animate(
            { clipPath: [clip.from, clip.to] },
            { duration: 460, easing: 'cubic-bezier(0.4, 0, 0.2, 1)', fill: 'forwards', pseudoElement: '::view-transition-new(root)' }
          );
        } catch {}
      }).catch(() => {});
    }
  }
  async function refreshNow() {
    try { await refresh(false); toast('已刷新'); } catch {}
  }
  const themeBtn = $('#btn-theme');
  if (themeBtn) themeBtn.addEventListener('click', () => toggleTheme(themeBtn));
  $('#btn-help').addEventListener('click', openHelp);
  $('#sheet-close').addEventListener('click', hideSheet);
  $('#scrim').addEventListener('click', hideSheet);
  const lbBox = $('#photo-lightbox');
  if (lbBox) {
    lbBox.addEventListener('click', (e) => { if (e.target === lbBox) closePhotoLightbox(); });
    const lbClose = $('#photo-lightbox-close'); if (lbClose) lbClose.addEventListener('click', closePhotoLightbox);
  }
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && e.target && e.target.id === 'sticker-label-edit') {
      e.preventDefault();
      const btn = document.querySelector('#sheet-body [data-action="sticker-save-label"]');
      if (btn && !btn.disabled) btn.click();
      return;
    }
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
      if (store.sheet) { hideSheet(); return; }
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
  const installInput = $('#file-install');
  if (installInput) installInput.addEventListener('change', async (e) => {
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
  const sheetBodyScroll = $('#sheet-body');
  if (sheetBodyScroll) sheetBodyScroll.addEventListener('scroll', proOnCfgScroll, { passive: true });
  window.addEventListener('resize', () => { if (PRO.cfgNav) proScheduleCfgNav(true); }, { passive: true });
  window.addEventListener('offline', () => { setHostStatus('网络已断开 · 显示上次内容'); setConnState('error'); });
  window.addEventListener('online', () => { refresh(true).catch(() => {}); });
  refresh(false, true).then(() => appearance.pull()).catch(() => {});
  document.addEventListener('change', async (e) => {
    const t = e.target;
    if (!t || !t.closest) return;
    if (t.closest('#appearance')) {
      try {
        if (t.name === 'paper') {
          themePreview = '';
          await appearance.set({ paper: t.value });
          syncAppearanceLive();
        } else if (t.name === 'seed' || t.name === 'seed-custom') {
          themePreview = '';
          await appearance.set({ seed: String(t.value).toLowerCase() }, { sync: t.name !== 'seed-custom' });
          if (t.name === 'seed-custom') { const known = THEME_SEEDS.some(([hex]) => hex === t.value); const custom = document.querySelector('#seed-custom-swatch'); if (custom) custom.toggleAttribute('data-on', !known); const hexEl = $('#seed-custom-hex'); if (hexEl) hexEl.textContent = known ? '' : String(t.value).toUpperCase(); }
          if (store.tab === 'appearance') render(true);
        } else if (t.name === 'variant') {
          themePreview = ''; await appearance.set({ variant: t.value }); syncAppearanceLive();
        } else if (t.name === 'mode') {
          themePreview = ''; await appearance.set({ mode: t.value }); syncAppearanceLive();
        } else if (t.name === 'contrast') {
          themePreview = ''; await appearance.set({ contrast: t.value }); syncAppearanceLive();
        } else if (t.name === 'scale') {
          await appearance.setScale(Number(t.value)); syncAppearanceLive();
        } else if (t.name === 'reading-line') {
          await appearance.setReading({ line: t.value }); syncAppearanceLive();
        } else if (t.name === 'reading-width') {
          await appearance.setReading({ width: t.value }); syncAppearanceLive();
        } else if (t.name === 'seed-image') {
          await appearance.pickImage(t);
        }
      } catch (err) { toast(err.message || String(err), true); }
    }
  });
  // 自选色块拖动时先本地预览，松手（change）再同步到宿主
  let seedPreviewFrame = 0;
  document.addEventListener('input', (e) => {
    const t = e.target;
    if (!t || t.name !== 'seed-custom') return;
    cancelAnimationFrame(seedPreviewFrame);
    const value = t.value;
    seedPreviewFrame = requestAnimationFrame(() => { appearance.set({ seed: value }, { sync: false }).catch(() => {}); });
  });
  setInterval(() => {
    if (document.visibilityState !== 'visible') return;
    refresh(true).catch(() => {});
    if (store.tab === 'logs') {
      if (store.logsMode === 'events') { if (store.eventsFollow && !store.eventStreamOn && !store.sheet) loadEvents(true).catch(() => {}); }
      else if (store.logFollow && !store.logStreamOn && !store.sheet) loadLogs(true).catch(() => {});
    }
  }, 4000);

  /* ==================== UI Pro：帮助速读中心与通用工具 ==================== */
  const PRO = {
    toastTimer: null, toastRemain: 0, toastEndAt: 0, toastPaused: false, toastAction: null,
    tLabels: new Map(), tStatus: new Map(), tInflight: false,
    picker: null, dirCache: {}, helpOpenIds: {}, cmdFilterCache: {}, cfgHay: new WeakMap(),
    suppressPop: false, fromPop: false,
    migWiz: null, recallSaving: false, draftSaving: false, syncBusy: '',
  };
  function proClone(v) { return v === undefined ? undefined : JSON.parse(JSON.stringify(v)); }
  function proSchemaMergedConfig(schema, config) {
    const out = proClone(config || {});
    const mergeNested = (defVal, curVal) => {
      if (defVal && typeof defVal === 'object' && !Array.isArray(defVal)) {
        const obj = (curVal && typeof curVal === 'object' && !Array.isArray(curVal)) ? curVal : {};
        const res = {};
        for (const k of Object.keys(defVal)) res[k] = mergeNested(defVal[k], obj[k]);
        for (const k of Object.keys(obj)) if (!(k in res)) res[k] = obj[k];
        return res;
      }
      return curVal === undefined ? proClone(defVal) : curVal;
    };
    for (const field of (schema || [])) {
      if (field.kind === 'table') {
        const def = (field.default && typeof field.default === 'object' && !Array.isArray(field.default)) ? field.default : {};
        if (field.widget === 'kv' || field.key === 'custom' || field.key === 'groups' || field.key === 'providers') {
          if (out[field.key] === undefined) out[field.key] = proClone(field.default || {});
          continue;
        }
        out[field.key] = mergeNested(def, out[field.key]);
      } else if (out[field.key] === undefined && field.default !== undefined) {
        out[field.key] = proClone(field.default);
      }
    }
    return out;
  }
  function proDraftConfig(pkg, feature) { return proSchemaMergedConfig(pkg.config_schema || [], feature.config || {}); }

  function proStable(v) {
    if (v === undefined) return '"__undef__"';
    if (v === null || typeof v !== 'object') return JSON.stringify(v);
    if (Array.isArray(v)) return '[' + v.map(proStable).join(',') + ']';
    return '{' + Object.keys(v).sort().map((k) => JSON.stringify(k) + ':' + proStable(v[k])).join(',') + '}';
  }
  function proNfkc(s) {
    let t = String(s == null ? '' : s);
    try { t = t.normalize('NFKC'); } catch {}
    return t.replace(/　/g, ' ').toLowerCase();
  }
  function proTerms(q) { return proNfkc(q).split(/\s+/).map((x) => x.trim()).filter(Boolean); }
  function proMatchTerms(hay, q) {
    const terms = Array.isArray(q) ? q : proTerms(q);
    if (!terms.length) return true;
    const h = proNfkc(hay);
    return terms.every((t) => h.includes(t));
  }
  function proEscRe(s) { return String(s).replace(/[.*+?^$()|[\]\\{}]/g, '\\$&'); }
  function proHi(text, terms) {
    const raw = String(text == null ? '' : text);
    const list = (terms || []).filter(Boolean).slice().sort((a, b) => b.length - a.length);
    if (!list.length) return esc(raw);
    const re = new RegExp('(' + list.map(proEscRe).join('|') + ')', 'gi');
    let out = '', last = 0, m;
    while ((m = re.exec(raw)) !== null) {
      out += esc(raw.slice(last, m.index)) + '<mark>' + esc(m[0]) + '</mark>';
      last = m.index + m[0].length;
      if (m[0].length === 0) { re.lastIndex += 1; last = re.lastIndex; }
    }
    out += esc(raw.slice(last));
    return out;
  }
  function proSecLabel(sec) {
    if (!sec) return '其他';
    if (SECTION_LABEL[sec]) return SECTION_LABEL[sec];
    return sec;
  }
  function proPrefixes() {
    if (store.help && Array.isArray(store.help.prefixes) && store.help.prefixes.length) return store.help.prefixes;
    if (store.data && store.data.host && Array.isArray(store.data.host.prefixes) && store.data.host.prefixes.length) return store.data.host.prefixes;
    return ['/'];
  }
  function proScopeLabel(scope) {
    const s = String(scope || '').toLowerCase();
    if (!s || s === 'any' || s === 'all') return '';
    if (s === 'group' || s === 'group_only') return '仅群聊';
    if (s === 'private' || s === 'user' || s === 'private_only') return '仅私聊';
    if (s === 'admin' || s === 'staff') return '管理员可用';
    if (s === 'owner') return '仅号主';
    return '';
  }
  function proCmdFull(c, prefixes, overridePrefix) {
    const args = String(c.args || '').trim();
    let head = c.name || '';
    if (c.prefix !== false) {
      const p = overridePrefix !== undefined ? overridePrefix : ((prefixes && prefixes[0]) || '/');
      head = p + head;
    }
    return head + (args ? ' ' + args : '');
  }
  async function proCopyText(text, btn, message) {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      // Local HTTP consoles may lack the secure-context clipboard API.
      const focus = document.activeElement;
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.readOnly = true;
      ta.style.cssText = 'position:fixed;inset:0;opacity:0;pointer-events:none';
      document.body.appendChild(ta);
      let ok = false;
      try {
        ta.select();
        ok = document.execCommand('copy');
      } catch { /* The browser may also block legacy clipboard access. */ }
      finally {
        ta.remove();
        focus?.focus({ preventScroll: true });
      }
      if (!ok) {
        window.prompt('自动复制受限，请手动复制', text);
        return;
      }
    }
    if (btn?.isConnected && btn.textContent !== '已复制') {
      const old = btn.textContent;
      btn.textContent = '已复制';
      setTimeout(() => { if (btn.isConnected) btn.textContent = old; }, 1500);
    }
    toast(message || '已复制：' + (text.length > 36 ? text.slice(0, 36) + '…' : text));
  }
  function proExtractPoints(helpText, cmds) {
    const raw = String(helpText || '').trim();
    if (!raw) return [];
    const noteHay = (cmds || []).map((c) => (c.note || '') + (c.detail || '')).join(' ');
    const parts = raw.split(/[；;。\n]+/).map((s) => s.replace(/^[-•*、\d.)\s]+/, '').trim()).filter((s) => s.length >= 6 && s.length <= 68);
    const out = [];
    for (const p of parts) {
      const key = p.slice(0, 10);
      if (key && noteHay.includes(key)) continue;
      if (out.some((x) => x.includes(key) || key.includes(x.slice(0, 10)))) continue;
      out.push(p);
      if (out.length >= 4) break;
    }
    return out;
  }
  function proRenderCmdItem(c, prefixes, terms, isHelp) {
    const full = proCmdFull(c, prefixes);
    const minCmd = c.prefix === false ? c.name : (((prefixes && prefixes[0]) || '/') + c.name);
    const allPrefixes = (prefixes || ['/']).filter((p) => p && p !== (prefixes[0] || '/'));
    const notes = proHi(c.note || '（暂无说明）', terms);
    const aliases = (c.aliases || []).filter(Boolean);
    const examples = (c.examples || []).filter(Boolean).slice(0, 3);
    const scopeChip = proScopeLabel(c.scope);
    const noPrefixChip = c.prefix === false ? '<span class="mini-tag">免前缀发送</span>' : '';
    const otherPrefixes = (c.prefix === false || !allPrefixes.length) ? '' : allPrefixes.slice(0, 2).map((p) => '<button type="button" class="cmd-alias-btn" data-action="pro-copy" data-copy="' + esc(p + c.name) + '" title="复制另一种前缀写法">' + esc(p + c.name) + '</button>').join('');
    const aliasHtml = aliases.length ? '<div class="cmd-meta"><span class="mini-tag">别名</span>' + aliases.map((a) => {
      const txt = c.prefix === false ? a : ((prefixes[0] || '/') + a);
      return '<button type="button" class="cmd-alias-btn" data-action="pro-copy" data-copy="' + esc(txt) + '" title="点击复制">' + proHi(a, terms) + '</button>';
    }).join('') + '</div>' : '';
    const exHtml = examples.length ? '<div class="cmd-ex"><span class="cmd-ex-label">示例</span>' + examples.map((ex) => {
      return '<button type="button" class="cmd-ex-btn" data-action="pro-copy" data-copy="' + esc(ex) + '" title="复制示例"><code>' + esc(ex) + '</code></button>';
    }).join('') + '</div>' : '';
    const detailHtml = c.detail ? '<details class="help-detail"><summary>参数与用法细节</summary><p class="p-desc" style="white-space:pre-wrap">' + esc(c.detail) + '</p></details>' : '';
    return '<div class="' + (isHelp ? 'help-cmd ' : '') + 'cmd-item" tabindex="-1" data-cmd-copy="' + esc(minCmd) + '">' +
      '<div class="cmd-top" title="点击指令复制可直接执行的短命令"><code class="help-code">' + proHi(full, terms) + '</code>' +
      '<button type="button" class="cmd-copy" data-action="pro-copy" data-copy="' + esc(minCmd) + '" aria-label="复制指令 ' + esc(minCmd) + '">复制</button></div>' +
      '<div class="cmd-note">' + notes + '</div>' +
      (scopeChip || noPrefixChip || otherPrefixes ? '<div class="cmd-meta">' + (scopeChip ? '<span class="mini-tag">' + esc(scopeChip) + '</span>' : '') + noPrefixChip + otherPrefixes + '</div>' : '') +
      (aliases.length ? '<div class="cmd-meta"><span class="mini-tag">别名</span>' + aliases.map((a) => { const txt = c.prefix === false ? a : ((prefixes[0] || '/') + a); return '<button type="button" class="cmd-alias-btn" data-action="pro-copy" data-copy="' + esc(txt) + '" title="点击复制">' + proHi(a, terms) + '</button>'; }).join('') + '</div>' : '') + exHtml + detailHtml + '</div>';
  }

  function openHelp(opts = {}) {
    if (!opts || typeof opts !== 'object' || typeof opts.type === 'string') opts = {};
    setBusy(1);
    const url = '/api/help' + (store.helpAll ? '?all=1' : '');
    return api(url).then((h) => {
      store.help = h;
      if (!opts.keepQuery) { store.helpQuery = opts.query || ''; store.helpCat = 'all'; store.helpPlugin = 'all'; store.helpOpenIds = {}; }
      store.sheet = { type: 'help' };
      store._sheetFresh = true;
      renderSheet(); showSheet();
      if (!opts.fromPop) proSyncUrl({}, true);
    }).catch((e) => toast('读取帮助失败：' + (e.message || e), true)).finally(() => setBusy(-1));
  }
  function renderHelpBody() {
    const h = store.help;
    if (!h) return '<div class="empty">正在读取帮助…</div>';
    const q = store.helpQuery || '';
    const feats = h.features || [];
    const catCounts = {};
    for (const f of feats) {
      const key = helpSection(f);
      const n = (f.commands || []).length;
      if (n) catCounts[key] = (catCounts[key] || 0) + n;
    }
    const catChip = (key, label, cnt) => '<button type="button" class="help-cat' + ((store.helpCat || 'all') === key ? ' active' : '') + '" data-action="help-cat" data-cat="' + esc(key) + '" data-base="' + esc(label) + '" data-count="' + (cnt || 0) + '" aria-pressed="' + ((store.helpCat || 'all') === key) + '">' + esc(label) + ((cnt || 0) ? ' ' + cnt : '') + '</button>';
    const catsHtml = '<div class="help-cats" role="group" aria-label="按功能分类筛选">' + catChip('all', '全部', (h.command_count || feats.reduce((n, f) => n + (f.commands || []).length, 0))) +
      SECTION_ORDER.filter((k) => catCounts[k]).map((k) => catChip(k, proSecLabel(k), catCounts[k])).join('') + '</div>';
    const jumpOpts = '<option value="all"' + ((store.helpPlugin || 'all') === 'all' ? ' selected' : '') + '>全部插件（共 ' + feats.length + ' 个）</option>' +
      feats.slice().sort((a, b) => (a.rank || 50) - (b.rank || 50)).map((f) => '<option value="' + esc(f.id) + '"' + (store.helpPlugin === f.id ? ' selected' : '') + '>' + esc(f.display_name) + '（' + (f.commands || []).length + ' 条）</option>').join('');
    return '<div class="help-sticky">' +
      '<div class="help-search-wrap"><input class="input" id="help-search-input" type="search" data-help-search placeholder="搜索指令、别名或说明（空格分隔多词）" autocomplete="off" value="' + esc(q) + '" aria-label="搜索指令">' +
      '<button type="button" class="help-clear" id="help-clear-btn" data-action="help-clear-q" aria-label="清空搜索"' + (q ? '' : ' hidden') + '>×</button></div>' +
      '<details class="help-options"><summary>' + workspace.svg('filter') + '按功能筛选</summary>' + catsHtml +
      '<div class="help-meta-row"><span id="help-count-text">正在统计…</span>' +
      '<button type="button" class="cmd-copy help-toggle" data-action="help-toggle-all">' + (store.helpAll ? '收起已停用插件' : '显示已停用插件') + '</button></div>' +
      '<select class="input help-jump" data-help-jump aria-label="选择插件速查">' + jumpOpts + '</select></details>' +
      '</div><div class="help-layout"><div class="help-side" id="help-side" aria-label="插件目录"></div><div id="help-results" style="min-width:0"></div></div>';
  }
  function proHelpFilterData() {
    const h = store.help || { features: [], prefixes: ['/'] };
    const prefixes = h.prefixes || ['/'];
    const q = (store.helpQuery || '').trim();
    const terms = proTerms(q);
    const cat = store.helpCat || 'all';
    const pid = store.helpPlugin || 'all';
    const searching = q.length > 0;
    const sideItems = [];
    const cards = [];
    let shownCmds = 0, shownPlugins = 0, totalCmds = 0, notesOnlyPlugins = 0, cmdPluginCount = 0;
    const catCounts = {};
    const sorted = (h.features || []).slice().sort((a, b) => ((a.rank || 50) - (b.rank || 50)));
    for (const f of sorted) totalCmds += (f.commands || []).length;
    for (const f of sorted) {
      const inSideScope = cat === 'all' || helpSection(f) === cat;
      if (inSideScope) {
        const active = pid === f.id ? ' active' : '';
        sideItems.push('<button type="button" class="help-side-item' + active + '" data-action="help-pick-plugin" data-pid="' + esc(f.id) + '" title="' + esc(f.display_name) + '"><span>' + esc(f.display_name) + '</span><small>' + ((f.commands || []).length ? (f.commands.length) : '说明') + '</small></button>');
      }
      if (cat !== 'all' && helpSection(f) !== cat) continue;
      if (!searching && pid !== 'all' && f.id !== pid) continue;
      const cmds = f.commands || [];
      const pluginSelfMatch = searching && proMatchTerms([f.display_name, f.id, f.tagline, f.summary, (f.keywords || []).join(' ')].join(' '), terms);
      const matched = searching ? cmds.filter((c) => pluginSelfMatch || proMatchTerms([c.name, (c.aliases || []).join(' '), c.note, c.args, c.detail || '', (c.examples || []).join(' ')].join(' '), terms)) : cmds;
      const points = proExtractPoints(f.help_text, cmds);
      const notesMatch = searching && matched.length === 0 && !pluginSelfMatch && proMatchTerms(f.help_text || '', terms);
      if (!matched.length && !notesMatch) continue;
      shownPlugins += 1; shownCmds += matched.length;
      { const ck = helpSection(f); catCounts[ck] = (catCounts[ck] || 0) + (matched.length || (notesMatch ? 1 : 0)); }
      if (matched.length) cmdPluginCount += 1; else notesOnlyPlugins += 1;
      const isOpen = searching ? true : (pid !== 'all' ? true : (store.helpOpenIds[f.id] !== undefined ? store.helpOpenIds[f.id] : shownPlugins <= 3));
      const tagline = f.tagline || f.summary || '';
      const cmdsHtml = matched.map((c) => proRenderCmdItem(c, prefixes, searching ? terms : [], true)).join('');
      const notesHtml = points.length ? '<details class="help-notes"><summary>使用要点速记（' + points.length + ' 条）</summary><ul>' + points.map((p) => '<li>' + proHi(p, searching ? terms : []) + '</li>').join('') + '</ul></details>' : '';
      cards.push('<details class="help-plugin" data-hp-id="' + esc(f.id) + '"' + (isOpen ? ' open' : '') + '>' +
        '<summary><div class="hp-title"><b>' + proHi(f.display_name, terms) + '</b>' + (tagline ? '<span>' + esc(tagline) + '</span>' : '') + '</div>' +
        (f.enabled === false ? '<span class="chip outline">已停用</span>' : '') +
        '<span class="hp-count">' + (matched.length ? (matched.length + ' 条') : '说明') + '</span></summary>' +
        '<div class="help-plugin-body">' + (cmdsHtml || '<div class="p-empty-inline">指令说明见下方要点</div>') + notesHtml + '</div></details>');
    }
    sideItems.unshift('<button type="button" class="help-side-item' + (pid === 'all' ? ' active' : '') + '" data-action="help-pick-plugin" data-pid="all"><span>全部插件</span><small>' + (h.features || []).length + '</small></button>');
    const summaryText = q
      ? ((shownCmds ? ('找到 ' + shownCmds + ' 条指令' + (cmdPluginCount ? ('（来自 ' + cmdPluginCount + ' 个插件）') : '')) : '') + (notesOnlyPlugins ? ((shownCmds ? '；' : '') + '另有 ' + notesOnlyPlugins + ' 个插件的使用说明提到关键词') : (!shownCmds ? '没有匹配' : '')))
      : ('显示 ' + shownPlugins + ' 个插件 · ' + shownCmds + ' 条指令');
    const bodyHtml = cards.length ? cards.join('') : '<div class="help-empty"><strong>没有找到匹配的指令</strong><p>试试缩短关键词，或清空筛选查看全部指令。</p><button type="button" class="tonal-btn outline" data-action="help-reset-filters" style="min-height:44px">清空搜索与筛选</button></div>';
    return { sideHtml: sideItems.join(''), bodyHtml, summaryText, catCounts, searching, shownCmds };
  }
  function proRenderHelpResultsDom() {
    if (!store.sheet || store.sheet.type !== 'help' || !store.help) return;
    const data = proHelpFilterData();
    const side = $('#help-side'), res = $('#help-results'), cnt = $('#help-count-text'), clr = $('#help-clear-btn');
    if (res) res.innerHTML = data.bodyHtml;
    if (side) {
      const expectedCount = (store.help.features || []).filter((f) => (store.helpCat || 'all') === 'all' || helpSection(f) === store.helpCat).length + 1;
      if (side.children.length !== expectedCount) side.innerHTML = data.sideHtml;
      side.querySelectorAll('.help-side-item').forEach((b) => b.classList.toggle('active', (b.dataset.pid || 'all') === (store.helpPlugin || 'all')));
    }
    if (cnt) cnt.textContent = data.summaryText;
    if (clr) clr.hidden = !(store.helpQuery || '').length;
    document.querySelectorAll('.help-sticky .help-cat').forEach((b) => {
      const key = b.dataset.cat || 'all';
      const base = b.dataset.base || '全部';
      const shown = data.searching ? (key === 'all' ? data.shownCmds : (data.catCounts[key] || 0)) : Number(b.dataset.count || 0);
      b.hidden = !!(data.searching && key !== 'all' && !shown);
      const txt = base + (shown ? ' ' + shown : '');
      if (b.textContent !== txt) b.textContent = txt;
      const on = key === (store.helpCat || 'all');
      b.classList.toggle('active', on); b.setAttribute('aria-pressed', String(on));
    });
  }

  /* ==================== UI Pro：全中文专属配置控件 ==================== */
  function proGetPath(obj, path) {
    let cur = obj;
    for (const k of path) {
      if (cur === null || cur === undefined || typeof cur !== 'object') return undefined;
      cur = cur[k];
    }
    return cur;
  }
  function proSetPath(obj, path, val) {
    let cur = obj;
    for (let i = 0; i < path.length - 1; i++) {
      const k = path[i];
      const nextIsIdx = typeof path[i + 1] === 'number';
      if (cur[k] === null || typeof cur[k] !== 'object') cur[k] = nextIsIdx ? [] : {};
      cur = cur[k];
    }
    cur[path[path.length - 1]] = val;
  }
  function proDelPath(obj, path) {
    let cur = obj;
    for (let i = 0; i < path.length - 1; i++) {
      if (cur === null || typeof cur !== 'object') return;
      cur = cur[path[i]];
    }
    if (cur && typeof cur === 'object') {
      const last = path[path.length - 1];
      if (Array.isArray(cur) && typeof last === 'number') cur.splice(last, 1);
      else delete cur[last];
    }
  }
  function proFieldByKey(feature, key) {
    const pkg = store.data && (store.data.plugins || []).find((p) => p.id === feature);
    return (pkg && (pkg.config_schema || []).find((f) => f.key === key)) || null;
  }
  function proHumanizeKey(key) {
    const map = {
      show_reason: '显示推荐理由', show_original_link: '显示原文链接', image_enabled: '启用图片生成',
      daily_max_blocks: '日报最多板块数', period_max_items: '周期报告最多条目数', daily_time: '日报发送时间',
      weekly_time: '周报发送时间', monthly_time: '月报发送时间', hot_topics_time: '热点榜发送时间', brief_times: '快讯时间点',
      resets_enabled: '额度重置提醒', reset_check_minutes: '额度重置检查间隔', min_items: '最少条数才推送',
      request_timeout_seconds: '请求超时时间', summary_max_chars: '摘要最大字数', image_max_items: '配图最多条数',
      forward_threshold_chars: '超过多少字转合并转发', forward_node_chars: '合并转发每段字数', send_interval_seconds: '发送间隔',
      send_interval_max_seconds: '发送最大间隔', leaderboard_max_items: '榜单最多条数', leaderboard_cache_minutes: '榜单缓存时间',
      realtime_interval_seconds: '实时轮询间隔', realtime_max_age_minutes: '实时资讯时效', realtime_max_items: '实时单次最多条数',
      realtime_max_per_hour: '实时每小时上限', card_scale: '卡片清晰度倍率', image_scale: '出图清晰度倍率',
      brief_enabled: '启用快讯精选', daily_enabled: '启用日报', weekly_enabled: '启用周报', monthly_enabled: '启用月报', hot_topics_enabled: '启用热点榜',
      default_action: '默认处理动作', mute_seconds: '默认禁言时长', exempt_users: '豁免用户', ignore_users: '忽略用户',
      rows_per_image: '每页名单行数', interval_seconds: '间隔秒数', burst: '单批最多人数', rest_seconds: '批次间休息秒数',
      max_per_run: '单次最多处理人数', grace_days: '宽限天数', batch: '单批处理人数', pause_seconds: '暂停秒数',
      mode: '模式', enabled: '开启', days: '天数', exempt: '豁免名单', text: '文案',
    };
    return map[key] || key;
  }
  function proFieldLabel(field) {
    const l = String(field.label || '').trim();
    if (!l || l === field.key || /^[a-z0-9_]+$/.test(l)) return proHumanizeKey(field.key);
    return l;
  }
  function proChoiceLabel(field, c) {
    const map = field.choice_labels;
    if (map && typeof map === 'object' && map[c] !== undefined && map[c] !== null) return String(map[c]);
    const dict = {
      auto: '自动', selected: '精选', all: '全部', normal: '适中', low: '低', high: '高', max: '最高', medium: '中',
      off: '关闭', light: '浅色', dark: '深色', staff: '管理员与号主', admin: '仅管理员', owner: '仅号主', any: '所有人',
      remind: '仅提醒', recall: '撤回消息', mute: '禁言', recall_mute: '撤回并禁言',
      relax: 'Relax 慢速（省钱）', fast: 'Fast 快速', turbo: 'Turbo 极速',
      file: '文件发送', voice: '语音条发送', video: '视频发送', both: '两种都发',
      bubble: '聊天气泡', forward: '合并转发', card: '卡片图片', text: '纯文本', image: '图片卡片',
      random: '随机', fixed: '固定', mention: '群里 @ 提醒', private: '私聊提醒',
    };
    return dict[c] !== undefined ? dict[c] : String(c);
  }
  function proUnitFor(field) {
    if (field.unit) return field.unit;
    const k = field.key || '';
    if (/_milliseconds$|_ms$/.test(k)) return '毫秒';
    if (/_seconds$|interval_seconds|cooldown_seconds/.test(k) || /秒/.test(field.label || '')) return '秒';
    if (/_minutes$/.test(k) || /分钟/.test(field.label || '')) return '分钟';
    if (/_hours$/.test(k) || /小时/.test(field.label || '')) return '小时';
    if (/_days$/.test(k) || /天数/.test(field.label || '')) return '天';
    if (/_chars$|max_chars/.test(k)) return '字';
    return '';
  }
  function proHumanDuration(field, val) {
    if (field.kind !== 'int' && field.kind !== 'float') return '';
    const n = Number(val);
    if (!Number.isFinite(n) || n <= 0) return '';
    const u = proUnitFor(field);
    let sec = null;
    if (u === '秒' || /_seconds$/.test(field.key)) sec = n;
    else if (u === '分钟' || /_minutes$/.test(field.key)) sec = n * 60;
    else if (u === '小时' || /_hours$/.test(field.key)) sec = n * 3600;
    else if (u === '天' || /_days$/.test(field.key)) {
      if (n < 60) return '';
      return '约合 ' + Math.round(n / 30) + ' 个月';
    }
    if (sec === null || sec < 60) return '';
    const fmt = (s) => {
      const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60), r = s % 60;
      const parts = [];
      if (d) parts.push(d + ' 天');
      if (h) parts.push(h + ' 小时');
      if (m) parts.push(m + ' 分钟');
      if (r && !d && !h) parts.push(r + ' 秒');
      return parts.slice(0, 3).join(' ');
    };
    return '约合 ' + fmt(sec);
  }
  function proIsTimeStr(s) { return typeof s === 'string' && /^([01]?\d|2[0-3]):[0-5]\d(:[0-5]\d)?$/.test(s.trim()); }
  function proNormTimeInput(v, keepSec) {
    const s = String(v || '').trim();
    if (!proIsTimeStr(s)) return null;
    const p = s.split(':');
    const hh = p[0].padStart(2, '0'), mm = p[1], ss = p[2] || '00';
    if (keepSec || p[2] !== undefined) return hh + ':' + mm + ':' + ss;
    return hh + ':' + mm;
  }
  function proWidgetType(field, val, feature) {
    const k = field.kind || 'string', w = field.widget || '', key = field.key || '';
    if (w === 'times') return 'time-list';
    if (feature === 'live_remind' && key === 'targets') return 'live-targets';
    if (k === 'tri') return 'tri';
    if (k === 'text-tri') return 'text-tri';
    if (k === 'bool') return 'bool';
    if (k === 'int' || k === 'float') return 'number';
    if (k === 'enum') return 'enum';
    if (k === 'secret') return 'secret';
    if (k === 'text') return 'text';
    if (w === 'time') return 'time';
    if (k === 'string') {
      if (/(_time|_start|_end)$/.test(key) && (proIsTimeStr(val || '') || /^(quiet_|daily_|weekly_|monthly_|hot_topics_)/.test(key))) return 'time';
      return 'string';
    }
    if (k === 'list') {
      if (w === 'templates') return 'templates';
      const arr = Array.isArray(val) ? val : [];
      if (w === 'targets') return 'targets';
      if (w === 'groups') return 'groups';
      if (w === 'users') return 'users';
      if (w === 'chips') return 'chips';
      if (field.choices && field.choices.length) return 'choice-chips';
      if (key === 'rules') return 'rules';
      if (key === 'targets') return 'targets';
      if (/^(brief_times|period_times)$/.test(key) || /_times$/.test(key) || (arr.length && arr.every(proIsTimeStr))) return 'time-list';
      if (w === 'urls' || key === 'feeds') return 'urls';
      if (arr.some((x) => x && typeof x === 'object')) return 'obj-list';
      return 'chips';
    }
    if (k === 'table') {
      if (w === 'kv') return 'kv-override';
      return 'sub-object';
    }
    return 'string';
  }
  function proSubSchema(tablePath, subKey, val, topField, feature = '') {
    const topKey = tablePath[0];
    const sc = { key: subKey, label: proHumanizeKey(subKey), kind: 'string', default: val === undefined ? '' : val, description: '', choices: [], widget: '', depends: null };
    if (typeof val === 'boolean') { sc.kind = 'bool'; sc.default = val; }
    else if (typeof val === 'number') { sc.kind = Number.isInteger(val) ? 'int' : 'float'; sc.default = val; }
    else if (Array.isArray(val)) { sc.kind = 'list'; sc.default = val.slice(); }
    else if (val && typeof val === 'object') { sc.kind = 'table'; sc.default = proClone(val); }
    if (topKey === 'providers') {
      if (subKey === 'api_base') { sc.kind = 'string'; sc.label = '接口地址'; sc.placeholder = 'https://...'; }
      if (subKey === 'api_key') { sc.kind = 'secret'; sc.label = '接口密钥'; sc.placeholder = 'sk-...'; }
      if (subKey === 'models') { sc.kind = 'list'; sc.widget = 'chips'; sc.label = '固定模型列表（可选）'; }
    }
    const tpl = (label, desc = '') => { sc.kind = 'list'; sc.widget = 'templates'; sc.default = Array.isArray(val) ? val.slice() : []; sc.label = label; sc.description = desc; };
    const chips = (label, widget = 'chips') => { sc.kind = 'list'; sc.widget = widget; sc.default = Array.isArray(val) ? val.slice() : []; sc.label = label; };
    if (feature === 'welcome') {
      if (topKey === 'join') {
        if (subKey === 'enabled') { sc.kind = 'bool'; sc.label = '进群时欢迎'; }
        if (subKey === 'text') tpl('欢迎词（多种说法随机发送）', '支持 {at} 真 @、{name}、{group}、{avatar}、{image}、{face:14}、{甲|乙} 与自定义占位符。全部删掉就不发文字。');
        if (subKey === 'recall_seconds') { sc.kind = 'int'; sc.label = '欢迎自动撤回'; sc.unit = '秒'; }
        if (subKey === 'images') chips('配图（图库文件名或图片直链）');
      } else if (topKey === 'leave') {
        if (subKey === 'enabled') { sc.kind = 'bool'; sc.label = '退群时说一声'; }
        if (subKey === 'text') tpl('主动退群文案');
        if (subKey === 'kicked_text') tpl('被移出文案（支持 {operator}）');
        if (subKey === 'recall_seconds') { sc.kind = 'int'; sc.label = '送别自动撤回'; sc.unit = '秒'; }
      } else if (topKey === 'verify') {
        if (subKey === 'enabled') { sc.kind = 'bool'; sc.label = '启用入群验证'; }
        if (subKey === 'mode') { sc.kind = 'enum'; sc.label = '验证方式'; sc.choices = ['any','answer','code','math']; sc.choice_labels = { any: '说任意一句话', answer: '发出口令', code: '回随机验证码', math: '算一道加法' }; }
        if (subKey === 'answers') chips('口令候选（任意一条命中即通过）');
        if (subKey === 'timeout_seconds') { sc.kind = 'int'; sc.label = '验证时限'; sc.unit = '秒'; sc.min = 5; sc.max = 86400; }
        if (subKey === 'attempts') { sc.kind = 'int'; sc.label = '最多答错次数（0 不限）'; sc.unit = '次'; sc.min = 0; sc.max = 20; }
        if (subKey === 'remind_seconds') chips('倒计时提醒时间点', 'chips');
        if (subKey === 'remind_merge_seconds') { sc.kind = 'int'; sc.label = '提醒合并窗口'; sc.unit = '秒'; sc.min = 0; sc.max = 120; }
        if (subKey === 'action') { sc.kind = 'enum'; sc.label = '未通过处理'; sc.choices = ['record','kick','mute']; sc.choice_labels = { record: '只记录留档', kick: '移出群聊', mute: '禁言' }; }
        if (subKey === 'record_days') { sc.kind = 'int'; sc.label = '留档保留天数'; sc.unit = '天'; }
        if (subKey === 'record_limit') { sc.kind = 'int'; sc.label = '每群留档上限'; sc.unit = '人'; }
        if (subKey === 'record_page_size') { sc.kind = 'int'; sc.label = '留档每页人数'; sc.unit = '人'; }
        if (subKey === 'record_review_hours') { sc.kind = 'int'; sc.label = '复核观察期'; sc.unit = '小时'; }
        if (subKey === 'mute_seconds') { sc.kind = 'int'; sc.label = '禁言时长'; sc.unit = '秒'; }
        if (subKey === 'kick_permanent') { sc.kind = 'bool'; sc.label = '移出后禁止再次申请'; }
        if (subKey === 'recall_unverified') { sc.kind = 'bool'; sc.label = '撤回验证通过前的发言'; }
        if (subKey === 'prompt_text') tpl('验证说明');
        if (subKey === 'remind_text') tpl('倒计时提醒');
        if (subKey === 'wrong_text') tpl('答错提示');
        if (subKey === 'pass_text') tpl('通过提示');
        if (subKey === 'fail_text') tpl('未通过提示');
        if (subKey === 'recall_seconds') { sc.kind = 'int'; sc.label = '验证结果自动撤回'; sc.unit = '秒'; }
      } else if (topKey === 'approve') {
        if (subKey === 'enabled') { sc.kind = 'bool'; sc.label = '自动审批入群申请'; }
        if (subKey === 'keywords') chips('自动通过关键词（留空=全部同意）');
        if (subKey === 'reject') { sc.kind = 'bool'; sc.label = '不匹配时自动拒绝'; }
        if (subKey === 'reject_message') { sc.kind = 'string'; sc.label = '拒绝说明'; }
      } else if (topKey === 'phrases_map') {
        const labels = { task_any: '{task} · 说任意一句话', task_answer: '{task} · 发出口令', task_code: '{task} · 回验证码', task_math: '{task} · 算加法', punish_kick: '{punish} · 移出', punish_mute: '{punish} · 禁言', punish_none: '{punish} · 记在案', chances: '{chances} 剩余次数', greeting_morning: '{greeting} · 早上', greeting_forenoon: '{greeting} · 上午', greeting_noon: '{greeting} · 中午', greeting_afternoon: '{greeting} · 下午', greeting_evening: '{greeting} · 晚上', greeting_night: '{greeting} · 深夜', crowd: '{name} · 人多时' };
        tpl(labels[subKey] || subKey);
      } else if (topKey === 'custom') {
        tpl('{' + subKey + '} 的内容');
      } else if (topKey === 'groups' && tablePath[1] !== undefined) {
        sc.omitIfEmpty = true;
        if (subKey === 'join_enabled' || subKey === 'leave_enabled' || subKey === 'verify_enabled' || subKey === 'approve_enabled' || subKey === 'enabled' || subKey === 'image') {
          sc.kind = 'tri';
          sc.label = { join_enabled: '进群欢迎开关', leave_enabled: '退群送别开关', verify_enabled: '入群验证开关', approve_enabled: '申请审批开关', enabled: '本群欢迎总开关', image: '本群配图开关' }[subKey];
        }
        if (subKey === 'join_text' || subKey === 'leave_text' || subKey === 'kicked_text' || subKey === 'text') {
          sc.kind = 'text-tri'; sc.label = { join_text: '本群欢迎词', leave_text: '本群主动退群文案', kicked_text: '本群被移出文案', text: '本群欢迎文案' }[subKey];
        }
        if (subKey === 'images') chips('本群欢迎配图');
        if (subKey === 'verify_mode') { sc.kind = 'enum'; sc.label = '本群验证方式'; sc.choices = ['any','answer','code','math']; sc.choice_labels = { any: '任意消息', answer: '口令', code: '验证码', math: '加法题' }; }
        if (subKey === 'answers' || subKey === 'keywords') chips(subKey === 'answers' ? '本群验证口令' : '本群申请通过关键词');
      }
    }
    if (feature === 'lurker') {
      if (topKey === 'list') {
        if (subKey === 'image') { sc.kind = 'bool'; sc.label = '名单出成长图'; }
        if (subKey === 'avatars') { sc.kind = 'bool'; sc.label = '长图带头像'; }
        if (subKey === 'rows_per_image') { sc.kind = 'int'; sc.label = '每条名单行数 / 每张图行数'; sc.unit = '行'; sc.min = 1; sc.max = 200; }
      } else if (topKey === 'pace') {
        const labels = { interval_seconds: ['每人间隔', '秒'], burst: ['每批人数', '人'], rest_seconds: ['每批休息', '秒'], max_per_run: ['单次最多移出', '人'] };
        if (labels[subKey]) { sc.kind = 'int'; sc.label = labels[subKey][0]; sc.unit = labels[subKey][1]; }
      } else if (topKey === 'warn') {
        const labels = { grace_days: ['提醒后宽限', '天'], batch: ['每条最多 @ 人数', '人'], pause_seconds: ['两条之间停顿', '秒'], escalate: ['到期自动移出', ''] };
        if (labels[subKey]) { if (subKey === 'escalate') { sc.kind = 'bool'; } else { sc.kind = 'int'; sc.unit = labels[subKey][1]; } sc.label = labels[subKey][0]; }
        if (subKey === 'mode') { sc.kind = 'enum'; sc.label = '提醒方式'; sc.choices = ['mention','digest','private','mention_private','digest_private']; sc.choice_labels = { mention: '群里 @ 每个人', digest: '群里一条不 @', private: '只私聊', mention_private: '群里 @ 并私聊', digest_private: '群里一条并私聊' }; }
        if (subKey === 'text') tpl('群里 @ 时说的话');
        if (subKey === 'digest_text') tpl('群里一条（不 @）时说的话');
        if (subKey === 'private_text') tpl('私聊时说的话');
      } else if (topKey === 'auto') {
        const labels = { max_kicks: ['每群一次最多移出', '人'], max_ratio: ['人数异常上限', '%'], time: ['每天几点检查', ''], warn: ['先提醒再移出', ''], enabled: ['启用自动清理', ''], announce: ['做完在群里说一声', ''] };
        if (labels[subKey]) { if (['warn','enabled','announce'].includes(subKey)) sc.kind = 'bool'; else if (subKey === 'time') { sc.kind = 'string'; sc.widget = 'time'; } else { sc.kind = 'int'; sc.unit = labels[subKey][1]; } sc.label = labels[subKey][0]; }
        if (subKey === 'groups') chips('自动清理哪些群', 'groups');
        if (subKey === 'weekdays') chips('每周哪几天（1=周一 … 7=周日）');
        if (subKey === 'announce_text') tpl('群里公告文案');
      } else if (topKey === 'groups' && tablePath[1] !== undefined) {
        sc.omitIfEmpty = true;
        if (subKey === 'days') { sc.kind = 'int'; sc.label = '潜水判定天数'; sc.unit = '天'; }
        if (subKey === 'min_messages') { sc.kind = 'int'; sc.label = '最少发言条数'; sc.unit = '条'; }
        if (subKey === 'newcomer_days') { sc.kind = 'int'; sc.label = '新人保护天数'; sc.unit = '天'; }
        if (subKey === 'exempt') chips('本群额外豁免账号', 'users');
      }
    }
    if (topKey === 'groups' && (tablePath[1] !== undefined) && feature !== 'welcome' && feature !== 'lurker') {
      sc.omitIfEmpty = true;
    }
    if (subKey === 'windows' && Array.isArray(val)) { sc.label = '时间段列表'; sc.placeholder = '09:00-12:00'; }
    if (subKey === 'weekdays' && Array.isArray(val)) { sc.label = '生效星期（1=周一 … 7=周日）'; sc.placeholder = '如 1,2,3,4,5'; }
    if (subKey === 'keep' && Array.isArray(val)) { sc.label = '只保留包含这些关键字的模型'; }
    if (subKey === 'drop' && Array.isArray(val)) { sc.label = '排除包含这些关键字的模型'; }
    if (subKey === 'providers' && Array.isArray(val)) { sc.label = '供应商顺序'; sc.widget = 'chips'; }
    if (subKey === 'mode' && sc.kind !== 'enum' && (subKey in (topField && topField.default || {}))) {
      sc.kind = 'string';
    }
    return sc;
  }
  function proEffectTag(field) {
    const k = field.key || '';
    const restart = /(^|_)(port|bind_addr|listen|work_dir|data_dir)$/.test(k);
    if (restart) return '<span class="p-effect restart" title="修改后重启插件进程生效">重启后生效</span>';
    return '<span class="p-effect" title="保存后自动热加载生效">保存即生效</span>';
  }
  function proDescHtml(field) {
    let d = String(field.description || '').trim();
    if (!d) return '';
    const jIdx = d.indexOf('{"');
    if (jIdx > 12) {
      let headPart = d.slice(0, jIdx).replace(/[：:，,；;\s]+$/, '');
      if (headPart.length >= 6) d = headPart + '。';
    }
    const fmt = (s) => esc(s).replace(/(\{[a-z_]+\})/g, '<code>$1</code>');
    if (d.length > 72 || d.includes('\n')) {
      let head = d.split(/[；;\n。]/)[0].trim();
      if (head.length > 52) head = head.slice(0, 52) + '…';
      return '<div class="p-desc">' + fmt(head) + '</div><details class="desc-more"><summary>查看完整说明</summary><p>' + fmt(d) + '</p></details>';
    }
    return '<div class="p-desc">' + fmt(d) + '</div>';
  }
  function proIsDirtyVal(cur, orig) { return proStable(cur === undefined ? null : cur) !== proStable(orig === undefined ? null : orig); }
  function proSyncSourceMeta(field) {
    const spec = String(field && field.sync_from || '').trim();
    if (!spec) return null;
    const m = spec.match(/^([^.:]+)[.:](.+)$/);
    if (!m) return null;
    const srcId = m[1], srcKey = m[2];
    const pkgs = (store.data && store.data.plugins) || [];
    const srcPkg = pkgs.find((p) => p.id === srcId) || pkgs.find((p) => (p.features || []).some((f) => f.id === srcId));
    const srcFeat = srcPkg && ((srcPkg.features || []).find((f) => f.id === srcId) || (srcPkg.features || [])[0]);
    const srcField = srcPkg && (srcPkg.config_schema || []).find((f) => f.key === srcKey);
    const val = srcFeat && srcFeat.config ? srcFeat.config[srcKey] : undefined;
    const isSet = val === '********' || (typeof val === 'string' && val.trim() !== '');
    return {
      spec, srcId, srcKey, available: !!srcPkg,
      srcName: (srcPkg && srcPkg.display_name) || srcId,
      srcFieldLabel: (srcField && srcField.label) || srcKey,
      isSet,
    };
  }

  function proRenderField(pkgId, feature, field, val, origVal, path, extraClass) {
    const draft = (store.drafts[pkgId] || {})[feature] || {};
    const cur = val !== undefined ? val : proGetPath(draft, path);
    let orig = origVal;
    if (orig === undefined) {
      const _pkg = store.data.plugins.find((p) => p.id === pkgId);
      const _feat = _pkg && (_pkg.features || []).find((f) => f.id === feature);
      orig = proGetPath(proSchemaMergedConfig((_pkg && _pkg.config_schema) || [], (_feat && _feat.config) || {}), path);
    }
    const wt = proWidgetType(field, cur, feature);
    const defVal = field.default !== undefined && field.default !== null ? field.default : (wt === 'list' || wt === 'chips' || wt === 'targets' || wt === 'groups' || wt === 'users' ? [] : (field.kind === 'table' ? {} : ''));
    const dirty = proIsDirtyVal(cur, orig);
    const err = fieldError(pkgId, feature, field.key);
    const pathStr = JSON.stringify(path);
    const label = proFieldLabel(field);
    const descOverride = (feature === 'live_remind' && field.key === 'targets') ? '每个推送群都要至少填 1 个主播（直播间号或抖音号），留空主播不会监控任何直播间。可点下方「挑群」或手动输入群号。' : '';
    const topKey = field.key;
    const isTop = path.length === 1;
    const settingAttr = isTop ? ' data-setting="' + esc(topKey) + '"' : '';
    const keyTag = (!isTop || field.advanced) ? '<span class="p-key-tag">' + esc(isTop ? topKey : path[path.length - 1]) + '</span>' : '';
    const resetBtn = '<button type="button" class="p-reset" data-action="pro-field-reset" data-feature="' + esc(feature) + '" data-key="' + esc(topKey) + '" data-field-key="' + esc(topKey) + '" title="恢复此项为默认值"' + (dirty ? '' : ' style="visibility:hidden"') + '>重置</button>';
    let inner = '';
    if (wt === 'bool') {
      const attrs = (isTop ? ' data-config data-kind="bool"' : ' data-pp="' + esc(pathStr) + '" data-pkind="bool"') + ' data-feature="' + esc(feature) + '" data-key="' + esc(topKey) + '"';
      if (isTop && topKey === 'enabled') {
        const pkg = store.data.plugins.find((p) => p.id === pkgId);
        const title = (pkg.features || []).length > 1 ? ('启用 ' + feature) : (label === '启用' || label === '开启' ? '启用' + pkg.display_name : label);
        return '<label class="feature-toggle p-field" data-master="true" data-path="' + esc(pathStr) + '" data-feature="' + esc(feature) + '" data-field-key="enabled"' + settingAttr + '>' +
          '<span class="feature-toggle-text"><b class="label">' + esc(title) + '</b><small data-feature-dirty-badge="' + esc(feature) + '"></small><span class="field-error-slot"></span></span>' +
          '<span class="switch"><input type="checkbox"' + attrs + (cur ? ' checked' : '') + ' aria-label="' + esc(title) + '"><span class="track"></span><span class="thumb"></span></span></label>';
      }
      return '<div class="p-field p-bool-row switch-row' + (extraClass ? ' ' + extraClass : '') + '"' + settingAttr + ' data-path="' + esc(pathStr) + '" data-feature="' + esc(feature) + '" data-field-key="' + esc(topKey) + '" data-master="' + (topKey === 'enabled') + '">' +
        '<div style="min-width:0;flex:1"><div class="label">' + esc(label) + (field.required ? ' *' : '') + (dirty ? '<span class="p-dirty">已改</span>' : '') + '</div>' +
        proDescHtml(field) + '<div class="field-error-slot"></div><div data-moot-slot="' + esc(pathStr) + '"></div></div>' +
        '<div style="display:flex;align-items:center;gap:4px;flex:none"><button type="button" class="p-reset" data-action="pro-field-reset" data-feature="' + esc(feature) + '" data-key="' + esc(topKey) + '" data-field-key="' + esc(topKey) + '" title="恢复此项默认值" style="visibility:' + (dirty ? 'visible' : 'hidden') + '">重置</button>' +
        '<label class="switch"><input type="checkbox"' + attrs + (cur ? ' checked' : '') + ' aria-label="' + esc(label) + '"><span class="track"></span><span class="thumb"></span></label></div></div>';
    }
    inner = proControlInner(pkgId, feature, field, cur, path, wt);
    const syncMeta = isTop ? proSyncSourceMeta(field) : null;
    if (syncMeta) {
      const syncStatus = syncMeta.available
        ? (syncMeta.isSet ? syncMeta.srcName + '已配置，可一键同步并保存' : syncMeta.srcName + '还没有配置「' + syncMeta.srcFieldLabel + '」')
        : '同步来源插件未安装';
      inner += '<div class="p-sync-row">' +
        '<button type="button" class="tonal-btn outline p-sync-btn" data-action="pro-sync-field" data-feature="' + esc(feature) + '" data-key="' + esc(topKey) + '"' + (syncMeta.available ? '' : ' disabled') + '>' + workspace.svg('refresh') + '<span>' + (syncMeta.available ? ('从' + esc(syncMeta.srcName) + '同步') : esc(syncMeta.srcName) + '未安装') + '</span></button>' +
        '<span class="p-sync-status' + (syncMeta.isSet ? ' ok' : '') + '" data-sync-status><i aria-hidden="true"></i>' + esc(syncStatus) + '</span>' +
        (syncMeta.available && !syncMeta.isSet ? '<button type="button" class="link-btn p-sync-open" data-action="open-plugin" data-id="' + esc(syncMeta.srcId) + '">去配置' + esc(syncMeta.srcName) + '</button>' : '') +
        '</div>';
    }
    const tag = wt === 'enum' && (field.choices || []).length <= 6 ? 'div' : 'div';
    const clsExtra = (extraClass ? ' ' + extraClass : '') + (['sub-object', 'kv-override'].includes(wt) ? ' is-object' : '') + (wt === 'templates' ? ' is-templates' : '') + (wt === 'obj-list' ? ' is-objlist' : '') + (wt === 'rules' ? ' is-rules' : '') + (wt === 'targets' || wt === 'live-targets' ? ' is-targets' : '');
    return '<' + tag + ' class="p-field' + clsExtra + '"' + settingAttr + ' data-widget="' + esc(wt) + '" data-path="' + esc(pathStr) + '" data-feature="' + esc(feature) + '" data-field-key="' + esc(topKey) + '">' +
      '<div class="p-label-row"><div class="p-label-left"><label for="' + esc('pf-' + feature + '-' + path.map(String).join('-').replace(/[^a-zA-Z0-9_-]/g, '_')) + '">' + esc(label) + (field.required ? ' *' : '') + '</label>' + keyTag + (dirty ? '<span class="p-dirty">已改</span>' : '') + '</div>' +
      '<div class="p-label-right">' + proEffectTag(field) + resetBtn + '</div></div>' +
      '<div class="p-inputs" data-inputs-slot="' + esc(pathStr) + '">' + inner + '</div>' +
      (descOverride ? '<div class="p-desc">' + esc(descOverride) + '</div>' : proDescHtml(field)) +
      '<div class="field-error-slot">' + (err ? '<div class="field-error" role="alert">' + esc(err) + '</div>' : '') + '</div>' +
      '<div data-moot-slot="' + esc(pathStr) + '"></div></div>';
  }

  function proControlInner(pkgId, feature, field, v, path, wt) {
    const cur = v === undefined ? field.default : v;
    const pathStr = JSON.stringify(path);
    const fid = 'pf-' + feature + '-' + path.map(String).join('-').replace(/[^a-zA-Z0-9_-]/g, '_');
    const common = (isTopLevelPath(path) ? ' data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '"' : ' data-pp="' + esc(pathStr) + '" data-feature="' + esc(feature) + '"');
    if (wt === 'number') {
      const kind = field.kind === 'float' ? 'float' : 'int';
      const unit = proUnitFor(field);
      const human = proHumanDuration(field, cur);
      const minA = field.min !== undefined && field.min !== null ? ' min="' + esc(field.min) + '"' : '';
      const maxA = field.max !== undefined && field.max !== null ? ' max="' + esc(field.max) + '"' : '';
      return '<div class="p-affix-wrap"><input class="input" id="' + esc(fid) + '" type="number" inputmode="' + (kind === 'int' ? 'numeric' : 'decimal') + '" step="' + (kind === 'float' ? 'any' : '1') + '"' + minA + maxA +
        common + (isTopLevelPath(path) ? ' data-kind="' + kind + '"' : ' data-pkind="' + kind + '"') + ' value="' + esc(cur === undefined || cur === null ? '' : cur) + '"' +
        (field.placeholder ? ' placeholder="' + esc(field.placeholder) + '"' : '') + ' aria-label="' + esc(proFieldLabel(field)) + '">' +
        (unit ? '<span class="p-unit">' + esc(unit) + '</span>' : '') + '</div>' +
        '<div class="p-human" data-human-for="' + esc(pathStr) + '"' + (human ? '' : ' hidden') + '>' + esc(human) + '</div>';
    }
    if (wt === 'enum') {
      const choices = field.choices || [];
      if (choices.length > 0 && choices.length <= 6) {
        return '<div class="p-seg" role="radiogroup" aria-label="' + esc(proFieldLabel(field)) + '">' + choices.map((c) => {
          const on = String(cur) === String(c);
          return '<button type="button" class="p-seg-btn' + (on ? ' on' : '') + '" role="radio" aria-checked="' + on + '" data-action="pro-enum-pick" data-feature="' + esc(feature) + '" data-val="' + esc(c) + '" data-path-attr="' + esc(pathStr) + '">' + esc(proChoiceLabel(field, c)) + '</button>';
        }).join('') + '</div>';
      }
      return '<select class="input" id="' + esc(fid) + '"' + common + ' data-kind="enum" data-pkind="enum" aria-label="' + esc(proFieldLabel(field)) + '">' +
        choices.map((c) => '<option value="' + esc(c) + '"' + (String(cur) === String(c) ? ' selected' : '') + '>' + esc(proChoiceLabel(field, c)) + '</option>').join('') + '</select>';
    }
    if (wt === 'secret') {
      const isSet = cur === '********' || cur === undefined || cur === null || cur === '';
      const placeholder = cur === '********' ? '已保存（••••••••），输入新值可覆盖，留空保持不变' : (cur ? '已输入内容，可修改' : (field.placeholder || '输入密钥'));
      const valAttr = (cur === '********' || cur === undefined || cur === null) ? '' : ' value="' + esc(cur) + '"';
      const innerIn = '<input class="input" id="' + esc(fid) + '" type="password" autocomplete="new-password"' + common +
        (isTopLevelPath(path) ? ' data-kind="secret"' : ' data-pkind="secret"') + valAttr + ' placeholder="' + esc(placeholder) + '" aria-label="' + esc(proFieldLabel(field)) + '">' +
        '<button type="button" class="p-eye" data-action="pro-eye" aria-label="显示或隐藏已输入内容">看</button>';
      const clearBtn = (isTopLevelPath(path) && (cur === '********' || cur === '')) ? '' : '';
      return '<div class="p-secret-row">' + innerIn + (cur === '********' ? '<button type="button" class="tonal-btn outline" data-action="clear-secret" data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" style="min-height:44px">清除已存密钥</button>' : '') + '</div>';
    }
    if (wt === 'tri') {
      const sv = (cur === true || cur === 'true') ? 'true' : (cur === false || cur === 'false' ? 'false' : '');
      return '<select class="input"' + common + ' data-pkind="tri" aria-label="' + esc(proFieldLabel(field)) + '">' +
        '<option value=""' + (sv === '' ? ' selected' : '') + '>跟随全局（不单独设置）</option>' +
        '<option value="true"' + (sv === 'true' ? ' selected' : '') + '>开启</option>' +
        '<option value="false"' + (sv === 'false' ? ' selected' : '') + '>关闭</option></select>';
    }
    if (wt === 'text-tri') {
      const mode = (v === undefined || v === null) ? 'follow' : (String(v) === '' ? 'none' : 'custom');
      const basePath = path.slice(0, -1);
      return '<select class="input"' + common + ' data-pkind="text-tri" data-welcome-text-mode="' + esc(JSON.stringify(path)) + '" aria-label="' + esc(proFieldLabel(field)) + '">' +
        '<option value="follow"' + (mode === 'follow' ? ' selected' : '') + '>跟随全局欢迎语</option>' +
        '<option value="custom"' + (mode === 'custom' ? ' selected' : '') + '>本群用专属文案</option>' +
        '<option value="none"' + (mode === 'none' ? ' selected' : '') + '>本群不发欢迎文字（只发图或不发）</option></select>' +
        '<div data-welcome-text-editor="' + esc(JSON.stringify(path)) + '"' + (mode === 'custom' ? '' : ' hidden') + ' style="margin-top:6px">' +
        '<input class="input" type="text" data-p-objpath="' + esc(JSON.stringify(path)) + '" data-pkind="string" value="' + esc(mode === 'custom' ? v : '') + '" placeholder="例如：欢迎 {name} 来到本群～" aria-label="本群专属欢迎文案">' + proTemplateExtras(field, mode === 'custom' ? String(v) : '欢迎 {name} 来到本群～', path, feature) + '</div>';
    }
    if (wt === 'time') {
      const s = proIsTimeStr(cur || '') ? cur : (cur || '');
      const hasSec = String(s).split(':').length === 3;
      return '<input class="input" id="' + esc(fid) + '" type="time" step="' + (hasSec ? '1' : '60') + '"' + common + ' data-pkind="time" data-kind="string" data-time-sec="' + (hasSec ? '1' : '0') + '" value="' + esc(String(s).slice(0, hasSec ? 8 : 5)) + '" aria-label="' + esc(proFieldLabel(field)) + '">';
    }
    if (wt === 'string' || wt === 'text') {
      const str = cur === undefined || cur === null ? '' : String(cur);
      const isUrl = field.widget === 'urls' || /url$|_url|_base$|api_base|site_url/.test(field.key) || /^https?:\/\//.test(str);
      const useArea = wt === 'text' || str.length > 90;
      const inputHtml = useArea
        ? '<textarea class="input" id="' + esc(fid) + '" rows="' + (str.length > 200 ? '4' : '3') + '"' + common + ' data-kind="' + (wt === 'text' ? 'text' : 'string') + '" data-pkind="string" placeholder="' + esc(field.placeholder || '') + '" aria-label="' + esc(proFieldLabel(field)) + '">' + esc(str) + '</textarea>'
        : '<input class="input" id="' + esc(fid) + '" type="' + (isUrl ? 'url' : 'text') + '"' + (isUrl ? ' inputmode="url"' : '') + common + ' data-kind="' + (wt === 'text' ? 'text' : 'string') + '" data-pkind="string" value="' + esc(str) + '" placeholder="' + esc(field.placeholder || '') + '" aria-label="' + esc(proFieldLabel(field)) + '">';
      return inputHtml + proTemplateExtras(field, str, path, feature);
    }
    if (wt === 'templates') return proTemplatesWidgetInner(pkgId, feature, field, cur, path);
    if (wt === 'chips' || wt === 'urls' || wt === 'choice-chips' || wt === 'groups' || wt === 'users') return proTagsWidgetInner(pkgId, feature, field, cur, path, wt);
    if (wt === 'time-list') return proTimeListInner(pkgId, feature, field, cur, path);
    if (wt === 'live-targets') return proLiveTargetsInner(pkgId, feature, field, cur, path);
    if (wt === 'targets') return proTargetsWidgetInner(pkgId, feature, field, cur, path);
    if (wt === 'rules') return proRulesWidgetInner(pkgId, feature, field, cur, path);
    if (wt === 'obj-list') return proObjListInner(pkgId, feature, field, cur, path);
    if (wt === 'kv-override') return proKvOverrideInner(pkgId, feature, field, cur, path);
    if (wt === 'sub-object') return proSubObjectInner(pkgId, feature, field, cur, path);
    return '<input class="input" value="' + esc(cur == null ? '' : cur) + '" readonly>';
  }
  function isTopLevelPath(path) { return Array.isArray(path) && path.length === 1; }

  function proListPushUniq(arr, vals) {
    let added = 0;
    for (const raw of vals) {
      const v = String(raw == null ? '' : raw).trim();
      if (v && !arr.includes(v)) { arr.push(v); added += 1; }
    }
    return added;
  }
  function proChoiceChipsInner(field, arr, path) {
    const choices = field.choices || [];
    return '<div class="p-seg" role="group" aria-label="' + esc(proFieldLabel(field)) + '">' + choices.map((c) => {
      const on = arr.map(String).includes(String(c));
      return '<button type="button" class="p-seg-btn' + (on ? ' on' : '') + '" aria-pressed="' + on + '" data-action="pro-toggle-choice" data-val="' + esc(c) + '">' + esc(proChoiceLabel(field, c)) + '</button>';
    }).join('') + '</div>';
  }
  function proTagLabelFor(item, wt) {
    if (wt === 'groups') {
      const lbl = PRO.tLabels.get('g:' + item);
      return lbl ? (lbl + '（' + item + '）') : ('群 ' + item);
    }
    if (wt === 'users') {
      const lbl = PRO.tLabels.get('u:' + item);
      return lbl ? (lbl + '（' + item + '）') : String(item);
    }
    return String(item);
  }
  function proTagsWidgetInner(pkgId, feature, field, cur, path, wt) {
    if (wt === 'choice-chips') return proChoiceChipsInner(field, Array.isArray(cur) ? cur : [], path);
    const arr = Array.isArray(cur) ? cur.map(String) : [];
    const pathStr = JSON.stringify(path);
    const tags = arr.length ? '<div class="p-tags">' + arr.map((item, i) =>
      '<span class="p-tag" data-tag-label="' + esc(wt + ':' + item) + '"><span class="p-tag-txt">' + esc(proTagLabelFor(item, wt)) + '</span><button type="button" class="p-tag-x" data-action="pro-list-del" data-idx="' + i + '" aria-label="移除 ' + esc(item) + '">×</button></span>'
    ).join('') + '</div>' : '<div class="p-empty-inline">尚未添加（留空时的含义见下方说明）</div>';
    const pickBtn = (wt === 'groups' || wt === 'users')
      ? '<button type="button" class="tonal-btn" data-action="open-picker" data-mode="' + (wt === 'groups' ? 'groups' : 'users') + '" data-target-kind="' + wt + '" style="min-height:44px">从列表挑选</button>' : '';
    const ph = field.placeholder || (wt === 'groups' ? '手动输入群号，多个用逗号或空格分隔' : wt === 'users' ? '输入 QQ 号或 wxid_，多个用逗号分隔' : wt === 'urls' ? '粘贴链接，回车添加' : '输入内容后回车添加');
    return tags + '<div class="p-add-row">' +
      '<input class="input" type="' + (wt === 'groups' ? 'number' : 'text') + '"' + (wt === 'groups' ? ' inputmode="numeric"' : '') + ' data-add-input placeholder="' + esc(ph) + '" aria-label="' + esc(proFieldLabel(field)) + ' 手动添加">' +
      pickBtn +
      '<button type="button" class="tonal-btn outline" data-action="pro-list-add" style="min-height:44px">添加</button></div>' +
      '<input type="hidden" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="widget-sync" value="">';
  }
  function proTemplatesWidgetInner(pkgId, feature, field, cur, path) {
    const arr = Array.isArray(cur) ? cur.map(String) : (typeof cur === 'string' && cur ? [cur] : []);
    const pathStr = JSON.stringify(path);
    const rows = arr.length ? arr.map((text, i) =>
      '<div class="p-tpl-card"><div class="p-tpl-head"><span>说法 ' + (i + 1) + '</span><button type="button" class="p-icon-btn" data-action="pro-tpl-del" data-idx="' + i + '" aria-label="删除第 ' + (i + 1) + ' 种说法">×</button></div>' +
      '<textarea class="input" rows="' + (text.length > 160 ? '3' : '2') + '" data-p-tpl data-idx="' + i + '" data-pp="' + esc(pathStr) + '" data-feature="' + esc(feature) + '" data-pkind="tpl" placeholder="输入文案，可留空；多种说法随机一种" aria-label="说法 ' + (i + 1) + '">' + esc(text) + '</textarea></div>'
    ).join('') : '<div class="p-empty-inline">还没有文案；留空表示这种情况不发消息。</div>';
    const vars = proTemplateVars(field, arr[0] || (field.description || ''), feature);
    const chips = vars.length ? '<div class="tpl-chips"><span class="cmd-ex-label">点按插入变量：</span>' + vars.map(([tok]) => '<button type="button" class="tpl-chip" data-action="pro-insert-var" data-tok="' + esc(tok) + '">' + esc(tok) + '</button>').join('') + '</div>' : '';
    const first = arr[0] || '';
    const preview = vars.length ? '<div class="tpl-preview-wrap"><div class="tpl-preview-label">发送效果预览（示例值）</div><div class="tpl-preview" data-tpl-preview="1">' + esc(proRenderTemplate(first || '（输入文案后这里实时预览）', vars)) + '</div></div>' : '';
    return '<div class="p-tpl-widget" data-tpl-vars="' + esc(JSON.stringify(vars)) + '">' + rows + '<div class="p-add-row"><button type="button" class="tonal-btn outline" data-action="pro-tpl-add" style="min-height:44px">+ 添加一种说法</button></div>' + chips + preview +
      '<input type="hidden" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="widget-sync" value=""></div>';
  }
  function proTimeListInner(pkgId, feature, field, cur, path) {
    const arr = Array.isArray(cur) ? cur.map(String) : [];
    const sample = arr[0] || '12:00';
    const keepSec = String(sample).split(':').length === 3;
    const tags = arr.length ? '<div class="p-tags">' + arr.map((t, i) =>
      '<span class="p-tag"><span class="p-tag-txt">' + esc(t) + '</span><button type="button" class="p-tag-x" data-action="pro-list-del" data-idx="' + i + '" aria-label="删除时间 ' + esc(t) + '">×</button></span>'
    ).join('') + '</div>' : '<div class="p-empty-inline">还没有添加时间点</div>';
    return tags + '<div class="p-add-row"><input class="input" type="time" step="' + (keepSec ? '1' : '60') + '" data-time-add-input value="12:00" aria-label="选择时间">' +
      '<button type="button" class="tonal-btn outline" data-action="pro-time-add" data-keep-sec="' + (keepSec ? '1' : '0') + '" style="min-height:44px">添加时间</button></div>' +
      '<input type="hidden" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="widget-sync" value="">';
  }
  function proParseTargetJs(raw, defaultPlat) {
    const s = String(raw || '').trim();
    if (!s) return null;
    let body = s, login = '';
    const pi = body.lastIndexOf('|');
    if (pi > 0 && pi < body.length - 1) { login = body.slice(pi + 1).trim(); body = body.slice(0, pi).trim(); }
    let plat = defaultPlat || 'red', kind = '', peer = body;
    const parts = body.split(':');
    if (parts.length >= 3 && ['group', 'user', 'private'].includes(parts[1].toLowerCase())) {
      plat = parts[0]; kind = parts[1].toLowerCase() === 'group' ? 'group' : 'private'; peer = parts.slice(2).join(':');
    } else if (parts.length === 2 && ['group', 'user', 'private'].includes(parts[0].toLowerCase())) {
      kind = parts[0].toLowerCase() === 'group' ? 'group' : 'private'; peer = parts.slice(1).join(':');
    } else if (parts.length === 2 && (parts[0] === 'wechat' || parts[0] === 'red')) {
      plat = parts[0]; kind = 'group'; peer = parts[1];
    }
    peer = peer.trim().replace(/^private:/, '');
    if (!kind) {
      if (peer.endsWith('@chatroom')) { kind = 'group'; if (!defaultPlat) plat = 'wechat'; }
      else if (peer.startsWith('wxid_') || peer.startsWith('gh_')) { kind = 'private'; if (!defaultPlat) plat = 'wechat'; }
      else kind = 'group';
    }
    return { platform: plat, kind, peer, login, norm: plat + ':' + kind + ':' + peer };
  }
  function proPlatShort(plat) { return (plat === 'wechat' || plat === 'wx') ? '微信' : (plat === 'red' || plat === 'qq' ? 'QQ' : (plat || 'QQ')); }
  function proTargetSyncLabel(raw, defaultPlat) {
    const t = proParseTargetJs(raw, defaultPlat);
    if (!t) return String(raw || '');
    const key = 't:' + t.norm + (t.login ? '|' + t.login : '');
    const cached = PRO.tLabels.get(key);
    if (cached) return cached;
    const platName = proPlatShort(t.platform);
    return (t.kind === 'group' ? (platName + '群 ') : (platName + '私聊 ')) + t.peer;
  }
  function proTargetsWidgetInner(pkgId, feature, field, cur, path) {
    const arr = Array.isArray(cur) ? cur.slice() : [];
    const draft = proGetDraftForField(pkgId, feature);
    const dplat = (draft && draft.platform) || 'red';
    const rows = arr.length ? '<div class="p-target-list">' + arr.map((item, i) => {
      const rawStr = typeof item === 'string' ? item : (item && (item.target || item.id)) || JSON.stringify(item);
      const t = proParseTargetJs(rawStr, dplat);
      const key = t ? ('t:' + t.norm + (t.login ? '|' + t.login : '')) : '';
      const rawLabel = proTargetSyncLabel(rawStr, dplat);
      const shortTitle = rawLabel.replace(/（[^）]*\d{4,}[^）]*）$/, '').trim() || rawLabel;
      const subLine = (t ? (proPlatShort(t.platform) + ' · ' + (t.kind === 'private' ? '私聊 ' : '群 ') + t.peer) : rawStr) + (t && rawStr !== t.norm && rawStr !== t.peer ? (' · ' + rawStr) : '') + (t && t.login ? (' · 账号 ' + t.login) : '');
      const cachedSt = key ? PRO.tStatus.get(key) : null;
      const stHtml = cachedSt
        ? ('<div class="p-t-status ' + (cachedSt.ok ? 'ok' : 'bad') + '" data-tstatus="' + esc(key) + '">' + esc(cachedSt.ok ? (cachedSt.self ? '✓ 可达（你自己）' : '✓ 可达') : ('不可达：' + (cachedSt.reason || '').slice(0, 30))) + '</div>')
        : ('<div class="p-t-status idle" data-tstatus="' + esc(key) + '">尚未检测可达性</div>');
      return '<div class="p-target-row"><span class="p-kind-badge ' + (t && t.kind === 'private' ? 'p' : 'g') + '">' + (t && t.kind === 'private' ? '私' : '群') + '</span>' +
        '<div class="p-target-main"><div class="p-t-title" data-tlabel="' + esc(key || rawStr) + '">' + esc(shortTitle) + '</div>' +
        '<div class="p-t-sub">' + esc(subLine) + '</div>' + stHtml + '</div>' +
        '<button type="button" class="p-icon-btn" data-action="pro-list-del" data-idx="' + i + '" aria-label="移除这个目标" title="移除">×</button></div>';
    }).join('') + '</div>' : '<div class="p-empty-inline">尚未指定去处。留空时按下方说明处理。</div>';
    const selfBtns = proSelfQuickButtonsHtml(arr);
    return rows + '<div class="p-quick-bar">' +
      '<button type="button" class="tonal-btn" data-action="open-picker" data-mode="targets" data-target-kind="targets" style="min-height:44px">+ 挑群 / 挑人添加</button>' +
      '<button type="button" class="tonal-btn outline" data-action="pro-validate-targets" style="min-height:44px">检测可达性</button>' +
      '</div>' + selfBtns +
      '<div class="p-add-row"><input class="input" type="text" data-add-input placeholder="也可手动输入：群号、private:QQ号 或 微信 wxid_" aria-label="手动添加推送目标">' +
      '<button type="button" class="tonal-btn outline" data-action="pro-target-add" style="min-height:44px">添加</button></div>' +
      '<input type="hidden" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="widget-sync" value="">';
  }
  function proSelfQuickButtonsHtml(existingArr) {
    const conns = (store.data && store.data.satori && store.data.satori.connections) || [];
    const out = [];
    for (const c of conns) {
      const online = connLive(c);
      if (!online || !c.self_id) continue;
      const isWx = (c.platform === 'wechat' || c.platform === 'wx');
      const target = isWx ? 'wechat:private:filehelper' : ('red:private:' + c.self_id);
      if (existingArr.some((x) => String(x).includes(target) || (!isWx && String(x) === 'private:' + c.self_id))) continue;
      const label = isWx ? '+ 微信文件传输助手' : '+ 我自己的 QQ 私聊';
      out.push('<button type="button" class="tonal-btn outline" title="' + esc(target) + '" data-action="pro-add-self-target" data-target-str="' + esc(target) + '" style="min-height:44px">' + esc(label) + '</button>');
    }
    return out.length ? '<div class="p-quick-bar">' + out.join('') + '</div>' : '';
  }
  function proGetDraftForField(pkgId, feature) {
    return store.drafts[pkgId] && store.drafts[pkgId][feature];
  }

  /* 违禁词规则列表 */
  function proRulesWidgetInner(pkgId, feature, field, cur, path) {
    const arr = Array.isArray(cur) ? cur : [];
    const draft = proGetDraftForField(pkgId, feature) || {};
    const defAct = draft.default_action || 'remind';
    const actions = [['remind', '仅提醒'], ['recall', '撤回消息'], ['mute', '禁言'], ['recall_mute', '撤回并禁言']];
    const rows = arr.map((raw, idx) => {
      const r = typeof raw === 'string' ? { match: raw, action: defAct } : (raw || {});
      const kw = r.match || r.keyword || '';
      const act = r.action || defAct;
      const showMin = act === 'mute' || act === 'recall_mute';
      const base = path.concat([idx]);
      return '<div class="p-rule-card" data-rule-idx="' + idx + '">' +
        '<div class="p-rule-top"><input class="input" type="text" data-p-objpath="' + esc(JSON.stringify(base.concat(['match']))) + '" data-feature="' + esc(feature) + '" value="' + esc(kw) + '" placeholder="关键词或违禁短语" aria-label="第 ' + (idx + 1) + ' 条规则的关键词">' +
        '<button type="button" class="p-icon-btn" data-action="pro-obj-del" data-idx="' + idx + '" aria-label="删除这条规则" title="删除规则">×</button></div>' +
        '<div class="p-rule-grid"><div><label class="p-mini-lab">处理动作</label><select class="input" data-p-ruleact="' + idx + '" data-path-base="' + esc(JSON.stringify(base)) + '" aria-label="处理动作">' +
        actions.map(([v, l]) => '<option value="' + v + '"' + (act === v ? ' selected' : '') + '>' + l + '</option>').join('') + '</select></div>' +
        '<div data-rule-min-box="' + idx + '"' + (showMin ? '' : ' hidden') + '><label class="p-mini-lab">禁言时长（分钟）</label><input class="input" type="number" min="1" max="43200" step="1" data-p-objpath="' + esc(JSON.stringify(base.concat(['minutes']))) + '" data-pkind="int" data-feature="' + esc(feature) + '" value="' + esc(r.minutes || Math.max(1, Math.round(Number(draft.mute_seconds || 600) / 60))) + '" aria-label="禁言分钟数"></div></div>' +
        '<div style="margin-top:6px"><label class="p-mini-lab">自定义提示语（可留空）</label><input class="input" type="text" data-p-objpath="' + esc(JSON.stringify(base.concat(['message']))) + '" data-pkind="opt-string" data-feature="' + esc(feature) + '" value="' + esc(r.message || '') + '" placeholder="命中后发给群友看的提示，留空用默认提示"></div></div>';
    }).join('');
    return '<div class="p-empty-inline" style="padding-top:0">共 ' + arr.length + ' 条规则；按顺序首次命中生效。聊天里用指令加的自定义词会在保存后与此表合并生效（不会重复写回此表）。</div>' +
      rows + '<div class="p-quick-bar"><button type="button" class="tonal-btn" data-action="pro-rule-add" style="min-height:44px">+ 新增违禁词规则</button></div>' +
      '<input type="hidden" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="widget-sync" value="">';
  }

  /* 直播提醒：群 + 主播列表（streamers 至少 1 个） */
  function proLiveTargetsInner(pkgId, feature, field, cur, path) {
    const arr = Array.isArray(cur) ? cur : [];
    const blocks = arr.map((raw, idx) => {
      const item = typeof raw === 'string' ? { group: raw, streamers: [] } : (raw || { group: '', streamers: [] });
      const group = item.group || '';
      const streams = Array.isArray(item.streamers) ? item.streamers : [];
      const base = path.concat([idx]);
      const stRows = streams.map((s, sidx) => {
        const so = typeof s === 'string' ? { rid: s, name: '' } : (s || {});
        return '<div class="p-srow">' +
          '<label class="p-lr-cell"><span class="p-mini-lab">直播间号 / 抖音号</span><input class="input" type="text" data-p-objpath="' + esc(JSON.stringify(base.concat(['streamers', sidx, 'rid']))) + '" data-pkind="string" data-feature="' + esc(feature) + '" value="' + esc(so.rid || '') + '" placeholder="如 12345678" aria-label="主播直播间号"></label>' +
          '<label class="p-lr-cell"><span class="p-mini-lab">备注名（可选）</span><input class="input" type="text" data-p-objpath="' + esc(JSON.stringify(base.concat(['streamers', sidx, 'name']))) + '" data-pkind="string" data-feature="' + esc(feature) + '" value="' + esc(so.name || '') + '" placeholder="显示用" aria-label="主播备注名"></label>' +
          '<button type="button" class="p-icon-btn" data-action="pro-lr-st-del" data-ti="' + idx + '" data-si="' + sidx + '" aria-label="删除该主播">×</button></div>';
      }).join('');
      const gLabel = proTagLabelFor(group, 'groups');
      return '<div class="p-group-card">' +
        '<div class="p-group-head"><div style="flex:1;min-width:0"><div class="p-mini-lab">推送到这个群</div>' +
        '<div style="display:flex;gap:6px;align-items:center;flex-wrap:wrap"><input class="input" type="text" style="flex:1;min-width:140px" data-p-objpath="' + esc(JSON.stringify(base.concat(['group']))) + '" data-pkind="string" data-feature="' + esc(feature) + '" value="' + esc(group) + '" placeholder="群号" aria-label="推送群号">' +
        '<button type="button" class="tonal-btn outline" data-action="pro-lr-pick-group" data-ti="' + idx + '" style="min-height:44px">挑群</button></div>' +
        (group ? '<div class="p-human">' + esc(gLabel) + '</div>' : '') + '</div>' +
        '<button type="button" class="p-icon-btn" data-action="pro-obj-del" data-idx="' + idx + '" aria-label="删除这个群目标" title="删除整个目标">×</button></div>' +
        '<div class="p-mini-lab" style="margin-top:8px">监控的主播（至少 1 个）</div>' +
        (streams.length ? stRows : '<div class="p-inline-warn">还没填主播：空主播列表不会监控任何直播间，请至少添加 1 个。</div>') +
        '<div class="p-quick-bar" style="margin-bottom:0"><button type="button" class="tonal-btn outline" data-action="pro-lr-st-add" data-ti="' + idx + '" style="min-height:44px">+ 添加主播</button></div></div>';
    }).join('');
    return blocks + '<div class="p-quick-bar"><button type="button" class="tonal-btn" data-action="pro-lr-target-add" style="min-height:44px">+ 新增推送群</button></div>' +
      '<input type="hidden" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="widget-sync" value="">';
  }

  /* 对象数组通用编辑器（扁平对象字段） */
  function proObjListInner(pkgId, feature, field, cur, path) {
    if (pkgId === 'live_remind' && field.key === 'targets') return proLiveTargetsInner(pkgId, feature, field, cur, path);
    const arr = Array.isArray(cur) ? cur : [];
    const sample = arr.find((x) => x && typeof x === 'object') || (Array.isArray(field.default) && field.default[0]) || { value: '' };
    const keys = Object.keys(sample).filter((k) => k !== 'source');
    if (keys.some((k) => sample[k] && typeof sample[k] === 'object' && !Array.isArray(sample[k]) && Object.values(sample[k]).some((v) => v && typeof v === 'object'))) {
      return '<div class="banner-card" style="margin:0"><div class="hint">这项配置结构较复杂（' + arr.length + ' 项），为避免写坏格式，请到对应专用面板里管理，或联系管理员导出备份后调整。</div></div>' +
        '<input type="hidden" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="widget-sync" value="">';
    }
    const cards = arr.map((item, idx) => {
      const o = (item && typeof item === 'object') ? item : {};
      const rows = keys.map((k) => {
        const subField = proSubSchema(path.concat([idx]), k, o[k], field, feature);
        return proRenderField(pkgId, feature, subField, o[k], o[k], path.concat([idx, k]));
      }).join('');
      return '<div class="p-group-card"><div class="p-group-head"><b>第 ' + (idx + 1) + ' 项</b><button type="button" class="p-icon-btn" data-action="pro-obj-del" data-idx="' + idx + '" aria-label="删除第 ' + (idx + 1) + ' 项">×</button></div>' + rows + '</div>';
    }).join('');
    return cards + '<div class="p-quick-bar"><button type="button" class="tonal-btn" data-action="pro-obj-add" data-sample="' + esc(JSON.stringify(sample)) + '" style="min-height:44px">+ 添加一项</button></div>' +
      '<input type="hidden" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="widget-sync" value="">';
  }

  /* 按群覆盖 kv（lurker.groups / welcome.groups 等）与通用键值表 */
  function proKvOverrideInner(pkgId, feature, field, cur, path) {
    const obj = (cur && typeof cur === 'object' && !Array.isArray(cur)) ? cur : {};
    const entries = Object.keys(obj).map((k) => [k, obj[k]]);
    const knownOverride = (feature === 'lurker' || feature === 'welcome') && field.key === 'groups';
    const blocks = entries.map(([gk, val], idx) => {
      const base = path.concat([gk]);
      let inner = '';
      if (knownOverride) {
        const subs = feature === 'lurker' ? ['days', 'min_messages', 'newcomer_days', 'exempt'] : ['join_enabled', 'join_text', 'images', 'leave_enabled', 'leave_text', 'kicked_text', 'verify_enabled', 'verify_mode', 'answers', 'approve_enabled', 'keywords'];
        inner = subs.map((sk) => {
          const sc = proSubSchema(base, sk, val ? val[sk] : undefined, field, feature);
          return proRenderField(pkgId, feature, sc, val ? val[sk] : undefined, undefined, base.concat([sk]));
        }).join('');
      } else if (val && typeof val === 'object' && !Array.isArray(val)) {
        inner = Object.keys(val).map((sk) => proRenderField(pkgId, feature, proSubSchema(base, sk, val[sk], field, feature), val[sk], undefined, base.concat([sk]))).join('') +
          '<div class="p-add-row" data-subadd-row><input class="input" data-subkey-name placeholder="再加一个设置项名称" aria-label="新增子键名称">' +
          '<button type="button" class="tonal-btn outline" data-action="pro-subkey-add" style="min-height:44px">添加子项</button></div>';
      } else {
        inner = '<input class="input" type="text" data-p-objpath="' + esc(JSON.stringify(base)) + '" data-pkind="string" data-feature="' + esc(feature) + '" value="' + esc(val == null ? '' : val) + '" placeholder="填值" aria-label="' + esc(gk) + ' 的值">';
      }
      return '<div class="p-group-card"><div class="p-group-head"><div><div class="p-mini-lab">群号 / 名称</div><div class="gk">' + esc(gk) + '</div>' +
        (knownOverride ? '<div class="p-human">' + esc(proTagLabelFor(gk, 'groups')) + '</div>' : '') + '</div>' +
        '<button type="button" class="tonal-btn outline" data-action="pro-kv-del" data-gk="' + esc(gk) + '" style="min-height:44px">移除此群</button></div>' + inner + '</div>';
    }).join('');
    return (blocks || '<div class="p-empty-inline">暂未添加单独覆盖的群；不加的群全部沿用上方全局设置。</div>') +
      '<div class="p-add-row"><input class="input" type="text" inputmode="numeric" data-kv-newkey placeholder="输入要单独设置的群号" aria-label="新增群覆盖的群号">' +
      '<button type="button" class="tonal-btn" data-action="pro-kv-add" style="min-height:44px">+ 添加这个群</button>' +
      (knownOverride ? '<button type="button" class="tonal-btn outline" data-action="open-picker" data-mode="groups" data-target-kind="groups" data-pick-for-key="1" style="min-height:44px">从群列表挑</button>' : '') +
      '</div><input type="hidden" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="widget-sync" value="">';
  }

  /* 递归子表编辑器（table 非 kv） */
  function proSubObjectInner(pkgId, feature, field, cur, path) {
    if (feature === 'gles' && field.key === 'subscriptions') {
      return '<div class="banner-card" style="margin:0"><div class="hint">定向订阅在 GLES 专用工作台里管理（可选班次、供应商、部位并预览排序单），此处不重复画容易填错的表单。当前已配置 ' + (Array.isArray(cur) ? cur.length : Object.keys(cur || {}).length) + ' 项。</div>' +
        '<div class="card-actions"><button type="button" class="tonal-btn primary" data-action="open-panel" data-id="gles" data-panel="gles_console" style="min-height:44px">打开 GLES 专用面板</button></div></div>';
    }
    if (feature === 'oai' && field.key === 'providers') {
      const names = Object.keys(cur || {});
      return '<div class="banner-card" style="margin:0"><div class="hint">模型供应商建议到「AI 供应商」专用页管理：填密钥、拉模型、测延迟一站完成，密钥只存在本机受保护目录。当前配置文件里有 ' + names.length + ' 个供应商' + (names.length ? '（' + names.map(esc).join('、') + '）' : '') + '。</div>' +
        '<div class="card-actions"><button type="button" class="tonal-btn primary" data-action="go-oai" style="min-height:44px">前往 AI 供应商页</button></div></div>';
    }
    const obj = (cur && typeof cur === 'object' && !Array.isArray(cur)) ? cur : {};
    const keys = Object.keys(obj).filter((k) => !(feature === 'welcome' && field.key === 'join' && (k === 'images' || k === 'image_enabled')));
    if (!keys.length) {
      return '<div class="p-empty-inline">当前为空表</div><div class="p-add-row" data-subadd-row><input class="input" data-subkey-name placeholder="设置项名称（如 max_messages）" aria-label="新增子键">' +
        '<button type="button" class="tonal-btn outline" data-action="pro-subkey-add" style="min-height:44px">添加设置项</button></div>' +
        '<input type="hidden" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="widget-sync" value="">';
    }
    const closed = (feature === 'welcome' && ['join', 'leave', 'verify', 'approve'].includes(field.key))
      || (feature === 'lurker' && ['list', 'pace', 'warn', 'auto'].includes(field.key));
    const rows = keys.map((k) => {
      const sc = proSubSchema(path, k, obj[k], field, feature);
      const wide = proFieldIsWide(pkgId, feature, sc, obj);
      return proRenderField(pkgId, feature, sc, obj[k], undefined, path.concat([k]), wide ? 'is-wide' : '');
    }).join('');
    const addRow = closed ? '' : '<div class="p-add-row" data-subadd-row><input class="input" data-subkey-name placeholder="再加一个子键名（可选）" aria-label="新增子键名">' +
      '<button type="button" class="tonal-btn outline" data-action="pro-subkey-add" style="min-height:44px">添加子项</button></div>';
    return '<div class="p-subbox">' + rows + '</div>' + addRow +
      '<input type="hidden" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="widget-sync" value="">';
  }

  /* 模板变量提示与实时预览 */
  const PRO_TPL_VARS = [
    ['{at}', '@小明'], ['{name}', '新伙伴'], ['{group}', '本群'], ['{days}', '7'], ['{deadline}', '周五 20:00'],
    ['{count}', '3'], ['{names}', '小明、阿华'], ['{action}', '撤回消息'], ['{rid}', '123456'], ['{title}', '今日热点'],
  ];
  function proTemplateVars(field, str, feature) {
    const feat = feature || '';
    if (feat === 'live_remind' && (field.key === 'start_text' || field.key === 'end_text')) return [['{name}', '小鹿']];
    if (feat === 'keyword_guard' && field.key === 'notice') return [['{at}', '@小明'], ['{keyword}', '加微信'], ['{action}', '撤回并提醒'], ['{duration}', '10 分钟']];
    if (feat === 'welcome') return [['{at}', '@新伙伴'], ['{name}', '小林'], ['{group}', '本群'], ['{user_id}', '10001'], ['{greeting}', '晚上好'], ['{timeout}', '5 分钟'], ['{remaining}', '1 分钟'], ['{task}', '发送「答案」'], ['{answer}', '答案'], ['{punish}', '移出群聊'], ['{chances}', '（还能再试 2 次）'], ['{operator}', '管理员'], ['{face:14}', '😊'], ['{image}', '配图'], ['{avatar}', '头像']];
    if (feat === 'lurker') return [['{at}', '@小林'], ['{names}', '小林、阿华'], ['{days}', '30'], ['{deadline}', '12 月 26 日'], ['{grace}', '3'], ['{count}', '12'], ['{group}', '本群']];
    const text = (field.description || '') + ' ' + (str || '');
    return PRO_TPL_VARS.filter(([tok]) => text.includes(tok));
  }
  function proRenderTemplate(tpl, vars) {
    let s = String(tpl || '');
    for (const [tok, sample] of vars) s = s.split(tok).join(sample);
    return s;
  }
  function proTemplateExtras(field, str, path, feature) {
    if (field.kind === 'secret') return '';
    const vars = proTemplateVars(field, str, feature);
    if (!vars.length) return '';
    return '<div class="tpl-chips"><span class="cmd-ex-label">点按插入变量：</span>' + vars.map(([tok]) =>
      '<button type="button" class="tpl-chip" data-action="pro-insert-var" data-tok="' + esc(tok) + '">' + esc(tok) + '</button>'
    ).join('') + '</div>' +
    '<div class="tpl-preview-wrap" data-tpl-preview-wrap><div class="tpl-preview-label">发送效果预览（示例值）</div><div class="tpl-preview" data-tpl-preview>' + esc(proRenderTemplate(str || '（输入文案后这里实时预览）', vars)) + '</div></div>';
  }
  function proRefreshTplPreview(field, path, str, root) {
    if (!root) return;
    const vars = proTemplateVars(field, str, root.dataset.feature || '');
    const box = root.querySelector('[data-tpl-preview]');
    if (box) box.textContent = proRenderTemplate(str || '（输入文案后这里实时预览）', vars);
  }

  /* ==================== UI Pro：字段联动、脏标记、保存与撤销 ==================== */
  function proDepsEval(draft, dep, schema) {
    if (!dep || dep === null) return { met: true, reason: '' };
    if (Array.isArray(dep)) {
      for (const d of dep) { const r = proDepsEval(draft, d, schema); if (!r.met) return r; }
      return { met: true, reason: '' };
    }
    if (typeof dep !== 'object') return { met: true, reason: '' };
    if (Array.isArray(dep.all)) {
      for (const d of dep.all) { const r = proDepsEval(draft, d, schema); if (!r.met) return r; }
      return { met: true, reason: '' };
    }
    if (Array.isArray(dep.any)) {
      const rs = dep.any.map((d) => proDepsEval(draft, d, schema));
      if (rs.some((r) => r.met)) return { met: true, reason: '' };
      return { met: false, reason: rs.map((r) => r.reason).filter(Boolean).join(' 或 ') || '未满足联动条件' };
    }
    const key = dep.key;
    if (!key) return { met: true, reason: '' };
    const cur = draft ? draft[key] : undefined;
    const depField = (schema || []).find((f) => f.key === key);
    const depLabel = depField ? proFieldLabel(depField) : proHumanizeKey(key);
    const eqVal = dep.equals !== undefined ? dep.equals : dep.eq;
    if (dep.not_equals !== undefined && proStable(cur) === proStable(dep.not_equals)) {
      return { met: false, reason: '当「' + depLabel + '」不等于 ' + String(dep.not_equals) + ' 时生效（当前不生效）' };
    }
    const inArr = Array.isArray(dep.in) ? dep.in : (Array.isArray(dep.values) ? dep.values : null);
    if (inArr && !inArr.some((x) => proStable(x) === proStable(cur))) {
      return { met: false, reason: '需将「' + depLabel + '」设为 ' + inArr.map((x) => proChoiceLabel(depField || { key }, x)).join(' / ') + ' 时才生效' };
    }
    if (eqVal !== undefined) {
      const met = proStable(cur) === proStable(eqVal);
      if (met) return { met: true, reason: '' };
      let reason;
      if (eqVal === true) reason = '需先开启「' + depLabel + '」';
      else if (eqVal === false) reason = '需先关闭「' + depLabel + '」';
      else reason = '需将「' + depLabel + '」设为「' + proChoiceLabel(depField || { key }, eqVal) + '」';
      return { met: false, reason: reason };
    }
    return { met: !!cur, reason: !!cur ? '' : ('需先开启「' + depLabel + '」') };
  }
  function proMasterField(schema) { return (schema || []).find((f) => f.key === 'enabled' && f.kind === 'bool') || null; }

  function proFeatureDirtyKeys(pkg, featureId) {
    const f = (pkg.features || []).find((x) => x.id === featureId);
    const draft = (store.drafts[pkg.id] || {})[featureId];
    if (!f || !draft) return [];
    const baseMap = store.draftBase && store.draftBase[pkg.id];
    const orig = (baseMap && baseMap[featureId] !== undefined) ? baseMap[featureId] : (f.config || {});
    const keys = new Set(Object.keys(orig).concat(Object.keys(draft)));
    const out = [];
    for (const k of keys) {
      const v = draft[k], ov = orig[k];
      if (v === undefined && ov === undefined) continue;
      if (v === '********' || v === '') {
        if (k && (f.config || {})[k] === '********' && v === '') {
          // secret 留空代表保持不变（清除操作显式置空除外）——为安全起见只有显式标记才判脏
        }
      }
      if (proStable(v) !== proStable(ov)) {
        // secret 输入框未触碰时 draft 保留 '********'，不会走到这里
        out.push(k);
      }
    }
    return out;
  }
  function proSheetDirtyKeys(pkgId) {
    const pkg = store.data && (store.data.plugins || []).find((p) => p.id === pkgId);
    if (!pkg) return { count: 0, byFeature: {}, labels: [] };
    const byFeature = {}, labels = [];
    let count = 0;
    const schema = pkg.config_schema || [];
    for (const f of pkg.features || []) {
      const ks = proFeatureDirtyKeys(pkg, f.id);
      if (ks.length) {
        byFeature[f.id] = ks;
        count += ks.length;
        for (const k of ks) {
          const fld = schema.find((s) => s.key === k);
          labels.push(fld ? proFieldLabel(fld) : k);
        }
      }
    }
    return { count, byFeature, labels };
  }
  function proSheetDirty() {
    if (!store.sheet || store.sheet.type !== 'plugin') return false;
    return proSheetDirtyKeys(store.sheet.id).count > 0;
  }

  function proRenderSaveBar() {
    const bar = $('#sheet-savebar');
    if (!bar) return;
    if (!store.sheet || store.sheet.type !== 'plugin' || !store.data) {
      if (!bar.hidden) bar.hidden = true;
      bar.classList.remove('is-dirty');
      return;
    }
    const pkg = store.data.plugins.find((p) => p.id === store.sheet.id);
    if (!pkg || pluginConfigPanel(pkg) || (!(pkg.config_schema || []).length && !proHasAnyDraft(pkg))) {
      if (!bar.hidden) bar.hidden = true;
      return;
    }
    const info = proSheetDirtyKeys(pkg.id);
    const firstFeat = (pkg.features && pkg.features[0]) ? pkg.features[0].id : pkg.id;
    const dirtyFeat = Object.keys(info.byFeature)[0] || firstFeat;
    let html;
    if (info.count > 0) {
      const sample = info.labels.slice(0, 3).join('、') + (info.labels.length > 3 ? ' 等' : '');
      html = '<div class="savebar-info"><b>有 ' + info.count + ' 项修改未保存</b><span>' + esc(sample) + '</span></div>' +
        '<div class="savebar-btns">' +
        '<button type="button" class="tonal-btn outline" data-action="pro-diff" data-feature="' + esc(dirtyFeat) + '">对比</button>' +
        '<button type="button" class="tonal-btn outline" data-action="pro-discard-all">放弃修改</button>' +
        '<button type="button" class="tonal-btn primary" data-action="save-config" data-feature="' + esc(dirtyFeat) + '" data-save-all-dirty="1">保存全部 (' + info.count + ')</button></div>';
    } else {
      const n = (pkg.config_schema || []).length;
      html = '<div class="savebar-info"><b>所有更改已保存</b><span>' + n + ' 项设置 · 改动会自动标记，保存即热生效</span></div>' +
        '<div class="savebar-btns"><button type="button" class="tonal-btn outline" data-action="save-config" data-feature="' + esc(firstFeat) + '" disabled>已保存</button></div>';
    }
    if (bar.dataset.lastHtml !== html) {
      bar.innerHTML = html;
      bar.dataset.lastHtml = html;
    }
    bar.classList.toggle('is-dirty', info.count > 0);
    bar.hidden = false;
  }
  function proHasAnyDraft(pkg) {
    const drafts = store.drafts[pkg.id] || {};
    return (pkg.features || []).some((f) => Object.keys(drafts[f.id] || {}).length > 0);
  }
  function proDiscardDraftForFeature(pkg, featureId) {
    const f = (pkg.features || []).find((x) => x.id === featureId);
    if (!f) return;
    if (!store.drafts[pkg.id]) store.drafts[pkg.id] = {};
    const mergedCfg = proDraftConfig(pkg, f);
    store.drafts[pkg.id][featureId] = proClone(mergedCfg);
    if (!store.draftBase) store.draftBase = {};
    if (!store.draftBase[pkg.id]) store.draftBase[pkg.id] = {};
    store.draftBase[pkg.id][featureId] = proClone(mergedCfg);
    const prefix = pkg.id + ':' + featureId + ':';
    for (const k of Object.keys(store.fieldErrors || {})) if (k.startsWith(prefix)) delete store.fieldErrors[k];
  }

  function proDepUsesKey(dep, key) {
    if (!dep || !key) return false;
    if (Array.isArray(dep)) return dep.some((d) => proDepUsesKey(d, key));
    if (typeof dep === 'object') {
      if (dep.key === key) return true;
      return Object.values(dep).some((v) => proDepUsesKey(v, key));
    }
    return false;
  }
  function proFieldDefault(scField) {
    let def = scField.default;
    if (def === undefined || def === null) def = scField.kind === 'list' ? [] : scField.kind === 'table' ? {} : (scField.kind === 'bool' ? false : (scField.kind === 'int' || scField.kind === 'float' ? 0 : ''));
    return def;
  }
  function proRefreshFieldChrome(wrap, pkg, schema, dirtyKeys) {
    if (!wrap || !wrap.isConnected || !wrap.dataset.path) return;
    const feature = wrap.dataset.feature;
    const draft = store.drafts[pkg.id] && store.drafts[pkg.id][feature];
    if (!draft) return;
    let path;
    try { path = JSON.parse(wrap.dataset.path); } catch { return; }
    const topKey = wrap.dataset.fieldKey;
    const scField = schema.find((s) => s.key === topKey) || { key: topKey, kind: 'string', label: topKey };
    const cur = proGetPath(draft, path);
    if (path.length === 1) {
      const dirty = dirtyKeys.get(feature)?.has(topKey);
      const labelBox = wrap.querySelector('.p-label-left') || wrap.querySelector('.label');
      if (labelBox) {
        const mark = labelBox.querySelector('.p-dirty');
        if (dirty && !mark) labelBox.insertAdjacentHTML('beforeend', '<span class="p-dirty">已改</span>');
        else if (!dirty && mark) mark.remove();
      }
      const rst = wrap.querySelector('.p-reset');
      if (rst) {
        const show = !!dirty;
        if (rst.style.visibility !== (show ? 'visible' : 'hidden')) rst.style.visibility = show ? 'visible' : 'hidden';
      }
      const depRes = proDepsEval(draft, scField.depends, schema);
      wrap.classList.toggle('p-moot', !depRes.met);
      const mslot = wrap.querySelector('[data-moot-slot]');
      if (mslot) {
        const sig = depRes.met ? '' : depRes.reason;
        if (mslot.dataset.msig !== sig) {
          mslot.dataset.msig = sig;
          mslot.innerHTML = sig ? '<div class="moot-note">当前不生效：' + esc(sig) + '</div>' : '';
        }
      }
      const inputBox = wrap.querySelector('.p-inputs') || wrap.querySelector('.switch');
      inputBox?.querySelectorAll('input:not([type="hidden"]), select, textarea, button').forEach((inp) => {
        if (!depRes.met && !inp.disabled) { inp.disabled = true; inp.dataset.disabledByDependency = '1'; }
        else if (depRes.met && inp.dataset.disabledByDependency) { inp.disabled = false; delete inp.dataset.disabledByDependency; }
      });
    } else {
      // 嵌套子字段：与实际保存配置（合并 schema 默认后）比较，缺省子项不算已改
      const defAt = proGetPath(scField.default, path.slice(1));
      const featObj = (pkg.features || []).find((x) => x.id === feature) || {};
      const origAt = proGetPath(proSchemaMergedConfig(schema, featObj.config || {}), path);
      const subDirty = proIsDirtyVal(cur, origAt);
      const rst = wrap.querySelector('.p-reset');
      if (rst) {
        const show = subDirty;
        if (rst.style.visibility !== (show ? 'visible' : 'hidden')) rst.style.visibility = show ? 'visible' : 'hidden';
        rst.dataset.subReset = '1';
      }
      const labelBox = wrap.querySelector('.p-label-left');
      if (labelBox) {
        const mark = labelBox.querySelector('.p-dirty');
        if (subDirty && !mark) labelBox.insertAdjacentHTML('beforeend', '<span class="p-dirty">已改</span>');
        else if (!subDirty && mark) mark.remove();
      }
      void defAt;
    }
  }
  function proUpdateConfigDirtyUi(pkgId) {
    if (!store.sheet || store.sheet.type !== 'plugin' || store.sheet.id !== pkgId) return;
    const body = $('#sheet-body'); if (!body) return;
    const info = proSheetDirtyKeys(pkgId);
    body.querySelectorAll('[data-cfg-dirty-count]').forEach((el) => { el.textContent = String(info.count); });
    body.querySelectorAll('.cfg-dirty-btn').forEach((btn) => {
      btn.disabled = info.count === 0 && !store.cfgDirtyOnly;
      btn.classList.toggle('on', !!store.cfgDirtyOnly);
      btn.setAttribute('aria-pressed', String(!!store.cfgDirtyOnly));
    });
    body.querySelectorAll('.cfg-group').forEach((group) => {
      const fields = Array.from(group.querySelectorAll('.p-field[data-path]')).filter((el) => !el.parentElement.closest('.p-field'));
      const dirty = fields.filter((el) => el.querySelector('.p-dirty')).length;
      const badge = group.querySelector('[data-cfg-group-dirty]');
      if (badge) { badge.hidden = dirty === 0; badge.textContent = dirty ? ('已改 ' + dirty) : ''; }
      if (group.id) {
        const sel = CSS.escape(group.id);
        body.querySelectorAll('[data-cfg-section-link="' + sel + '"], [data-cfg-locator-link="' + sel + '"]').forEach((link) => {
          const dot = link.querySelector('.cfg-nav-dot'); if (dot) dot.hidden = dirty === 0;
        });
      }
    });
  }
  function proApplyConfigFilter(pkgId) {
    if (!store.sheet || store.sheet.type !== 'plugin' || store.sheet.id !== pkgId) return;
    const body = $('#sheet-body'); if (!body) return;
    const forms = Array.from(body.querySelectorAll('[data-feature-form]'));
    if (!forms.length) return;
    const terms = proTerms(store.cfgQuery || '');
    const dirtyOnly = !!store.cfgDirtyOnly;
    const active = !!terms.length || dirtyOnly;
    let shownTotal = 0, allTotal = 0;
    forms.forEach((form) => {
      const topFields = Array.from(form.querySelectorAll('.p-field[data-path]')).filter((el) => !el.parentElement.closest('.p-field'));
      allTotal += topFields.length;
      for (const field of topFields) {
        let hay = PRO.cfgHay.get(field);
        if (hay === undefined) {
          hay = proNfkc((field.querySelector('label, .label')?.textContent || '') + ' ' + (field.textContent || '') + ' ' + (field.dataset.path || '') + ' ' + (field.dataset.fieldKey || ''));
          PRO.cfgHay.set(field, hay);
        }
        const dirty = !!field.querySelector('.p-dirty');
        const show = (!terms.length || terms.every((t) => hay.includes(t))) && (!dirtyOnly || dirty);
        if (field.hidden !== !show) field.hidden = !show;
        if (show) shownTotal += 1;
      }
      form.querySelectorAll('.cfg-group').forEach((group) => {
        const fields = Array.from(group.querySelectorAll('.p-field[data-path]')).filter((el) => !el.parentElement.closest('.p-field'));
        const vis = fields.filter((el) => !el.hidden).length;
        group.hidden = vis === 0;
        const cnt = group.querySelector('[data-cfg-count]');
        if (cnt) cnt.textContent = active ? (vis + ' / ' + fields.length + ' 项') : (fields.length + ' 项');
        if (group.id) {
          const sel = CSS.escape(group.id);
          body.querySelectorAll('[data-cfg-section-link="' + sel + '"], [data-cfg-locator-link="' + sel + '"]').forEach((link) => {
            if (link.hidden !== (vis === 0)) link.hidden = vis === 0;
          });
        }
      });
      const adv = form.querySelector('details.cfg-advanced');
      if (adv) {
        if (active) {
          const hasVisible = Array.from(adv.querySelectorAll('.cfg-group')).some((g) => !g.hidden);
          if (hasVisible && !adv.open) { adv.open = true; adv.dataset.autoOpened = '1'; }
        } else if (adv.dataset.autoOpened) { adv.open = false; delete adv.dataset.autoOpened; }
      }
      const extra = form.querySelector('details.cfg-extra');
      if (extra) extra.hidden = active;
      const empty = form.querySelector('[data-cfg-empty]');
      if (empty) empty.hidden = shownTotal !== 0;
      const count = form.querySelector('[data-cfg-result-count]');
      if (count) count.textContent = active ? ('匹配 ' + shownTotal + ' / ' + allTotal + ' 项') : ('共 ' + allTotal + ' 项');
      const clear = form.querySelector('.cfg-search-clear');
      if (clear) clear.hidden = !(store.cfgQuery || '').trim();
      form.querySelectorAll('.cfg-dirty-btn').forEach((btn) => { btn.classList.toggle('on', dirtyOnly); btn.setAttribute('aria-pressed', String(dirtyOnly)); });
      const search = form.querySelector('[data-cfg-search]');
      if (search && search.value !== (store.cfgQuery || '')) search.value = store.cfgQuery || '';
    });
    if (PRO.cfgNav) proScheduleCfgNav(true);
  }
  let cfgNavRaf = 0;
  let cfgBackTopTimer = 0;
  function proCfgSyncBackTop(show) {
    const btn = $('#sheet-backtop');
    if (!btn) return;
    const on = !!show;
    clearTimeout(cfgBackTopTimer);
    if (on) {
      if (btn.hidden) btn.hidden = false;
      btn.setAttribute('aria-hidden', 'false');
      btn.removeAttribute('tabindex');
      if (!btn.classList.contains('show')) requestAnimationFrame(() => {
        if (btn.getAttribute('aria-hidden') === 'false') btn.classList.add('show');
      });
    } else {
      btn.classList.remove('show');
      btn.setAttribute('aria-hidden', 'true');
      btn.setAttribute('tabindex', '-1');
      cfgBackTopTimer = setTimeout(() => {
        if (!btn.classList.contains('show')) btn.hidden = true;
      }, 200);
    }
  }
  function proCfgActiveLinks(root, activeId) {
    if (!root) return;
    root.querySelectorAll('[data-cfg-section-link]').forEach((b) => {
      const on = b.dataset.cfgSectionLink === activeId;
      if (b.classList.contains('active') !== on) b.classList.toggle('active', on);
      if (on) b.setAttribute('aria-current', 'true'); else b.removeAttribute('aria-current');
    });
    root.querySelectorAll('[data-cfg-locator-link]').forEach((b) => {
      const on = b.dataset.cfgLocatorLink === activeId;
      if (b.classList.contains('active') !== on) b.classList.toggle('active', on);
      if (on) b.setAttribute('aria-current', 'true'); else b.removeAttribute('aria-current');
    });
    const nav = PRO.cfgNav;
    if (nav && nav.locator && activeId) {
      const track = nav.locator.querySelector('[data-cfg-locator-track]');
      const chip = nav.locator.querySelector('[data-cfg-locator-link="' + CSS.escape(activeId) + '"]');
      if (track && chip) {
        const target = Math.max(0, Math.min(track.scrollWidth - track.clientWidth, chip.offsetLeft - track.clientWidth / 2 + chip.clientWidth / 2));
        if (Math.abs(track.scrollLeft - target) > 6) {
          const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
          try { track.scrollTo({ left: target, behavior: reduce ? 'auto' : 'smooth' }); } catch { track.scrollLeft = target; }
        }
      }
    }
  }
  function proMeasureCfgNav() {
    const nav = PRO.cfgNav;
    if (!nav) return;
    const { body, form, toolbar } = nav;
    if (!body.isConnected || !form.isConnected) { PRO.cfgNav = null; proCfgSyncBackTop(false); return; }
    const br = body.getBoundingClientRect();
    nav.stickH = toolbar ? toolbar.getBoundingClientRect().height : 0;
    const items = [];
    form.querySelectorAll('.cfg-group').forEach((g) => {
      if (g.hidden || g.closest('[hidden]')) return;
      const cs = getComputedStyle(g);
      if (cs.display === 'none') return;
      const r = g.getBoundingClientRect();
      if (r.width <= 0 && r.height <= 0) return;
      items.push({ id: g.id, el: g, top: Math.max(0, r.top - br.top + body.scrollTop) });
    });
    nav.items = items;
    nav.measured = true;
  }
  function proUpdateCfgNav(force = false) {
    const nav = PRO.cfgNav;
    if (!nav || !store.sheet || store.sheet.type !== 'plugin') { proCfgSyncBackTop(false); return; }
    if (!nav.measured) proMeasureCfgNav();
    if (!PRO.cfgNav) return;
    const { body, form, items } = nav;
    const y = body.scrollTop;
    const max = Math.max(1, body.scrollHeight - body.clientHeight);
    const ratio = Math.max(0, Math.min(1, y / max));
    const progress = form.querySelector('[data-cfg-progress]');
    if (progress) progress.style.transform = 'scaleX(' + ratio.toFixed(4) + ')';
    const threshold = y + (nav.stickH || 0) + 30;
    let activeId = '';
    for (const it of items) { if (it.top <= threshold) activeId = it.id; else break; }
    if (!activeId && items.length) activeId = items[0].id;
    if (activeId && (activeId !== nav.active || force)) {
      nav.active = activeId;
      proCfgActiveLinks(form, activeId);
    }
    const showTop = y > 260;
    if (nav.showTop !== showTop || force) { nav.showTop = showTop; proCfgSyncBackTop(showTop); }
    nav.tick = false;
  }
  function proScheduleCfgNav(measure = false) {
    const nav = PRO.cfgNav;
    if (!nav) { const b = $('#sheet-backtop'); if (b && b.classList.contains('show')) proCfgSyncBackTop(false); return; }
    if (measure) nav.measured = false;
    if (cfgNavRaf) return;
    cfgNavRaf = requestAnimationFrame(() => { cfgNavRaf = 0; proUpdateCfgNav(false); });
  }
  function proInitCfgNav() {
    if (cfgNavRaf) { cancelAnimationFrame(cfgNavRaf); cfgNavRaf = 0; }
    if (!store.sheet || store.sheet.type !== 'plugin') { PRO.cfgNav = null; proCfgSyncBackTop(false); return; }
    const body = $('#sheet-body');
    const form = body && body.querySelector('[data-feature-form]');
    if (!body || !form) { PRO.cfgNav = null; proCfgSyncBackTop(false); return; }
    const nav = { body, form, toolbar: form.querySelector('.cfg-toolbar'), locator: form.querySelector('.cfg-locator'), items: [], measured: false, active: '', showTop: false, tick: false, stickH: 0 };
    PRO.cfgNav = nav;
    proMeasureCfgNav();
    proUpdateCfgNav(true);
    requestAnimationFrame(() => {
      if (PRO.cfgNav !== nav) return;
      nav.measured = false;
      nav.active = '';
      proUpdateCfgNav(true);
    });
  }
  function proOnCfgScroll() {
    const nav = PRO.cfgNav;
    if (!nav) { const b = $('#sheet-backtop'); if (b && b.classList.contains('show')) proCfgSyncBackTop(false); return; }
    if (nav.tick) return;
    nav.tick = true;
    requestAnimationFrame(() => { if (PRO.cfgNav === nav) proUpdateCfgNav(false); else nav.tick = false; });
  }
  function proCfgScrollTop() {
    const body = $('#sheet-body'); if (!body) return;
    const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
    try { body.scrollTo({ top: 0, behavior: reduce ? 'auto' : 'smooth' }); } catch { body.scrollTop = 0; }
    const nav = PRO.cfgNav; if (nav) nav.active = '';
    proUpdateCfgNav(true);
  }
  function proCfgJump(targetId) {
    const s = store.sheet; if (!s || s.type !== 'plugin') return;
    const body = $('#sheet-body');
    const target = document.getElementById(targetId || '');
    if (!body || !target) return;
    const det = target.closest('details');
    if (det && !det.open) det.open = true;
    const nav = PRO.cfgNav;
    const tb = (nav && nav.toolbar) || body.querySelector('.cfg-toolbar');
    const off = Math.max(12, (tb ? tb.getBoundingClientRect().height : 0) + 10);
    const top = target.getBoundingClientRect().top - body.getBoundingClientRect().top + body.scrollTop - off;
    const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
    try { body.scrollTo({ top: Math.max(0, top), behavior: reduce ? 'auto' : 'smooth' }); } catch { body.scrollTop = Math.max(0, top); }
    if (nav) { nav.active = target.id; nav.measured = false; }
    const form = body.querySelector('[data-feature-form]');
    proCfgActiveLinks(form || body, target.id);
    requestAnimationFrame(() => { if (PRO.cfgNav) { PRO.cfgNav.measured = false; proUpdateCfgNav(false); } });
  }
  function proRefreshChrome(changedEl) {
    if (!store.sheet || store.sheet.type !== 'plugin' || !store.data) return;
    const pkg = store.data.plugins.find((p) => p.id === store.sheet.id);
    if (!pkg) return;
    const schema = pkg.config_schema || [];
    const dirtyKeys = new Map();
    for (const f of pkg.features || []) {
      const draft = store.drafts[pkg.id] && store.drafts[pkg.id][f.id];
      if (!draft) continue;
      const ks = new Set(proFeatureDirtyKeys(pkg, f.id));
      dirtyKeys.set(f.id, ks);
      const badge = document.querySelector('[data-feature-dirty-badge="' + CSS.escape(f.id) + '"]');
      if (badge) {
        const txt = ks.has('enabled') ? (draft.enabled ? '保存后启用' : '保存后停用，配置和数据会保留')
          : draft.enabled === false ? '已停用，仍可编辑设置' : (f.running ? '正在运行' : '已启用，按需启动');
        if (badge.textContent !== txt) badge.textContent = txt;
      }
    }
    let targetWraps = null;
    if (changedEl && changedEl.closest) {
      const feature = changedEl.dataset.feature || (changedEl.closest('[data-feature]')?.dataset.feature) || '';
      let key = changedEl.dataset.key || '';
      if (!key) {
        try {
          const raw = changedEl.dataset.pp || changedEl.dataset.pObjpath || '';
          if (raw) { const p = JSON.parse(raw); if (Array.isArray(p)) key = String(p[0] || ''); }
        } catch {}
      }
      const depends = schema.some((f) => proDepUsesKey(f.depends, key));
      const fieldWrap = changedEl.closest('.p-field');
      if (fieldWrap && key && key !== 'enabled' && !depends && (pkg.features || []).length === 1) {
        let topWrap = fieldWrap;
        for (;;) {
          const parentField = topWrap.parentElement && topWrap.parentElement.closest('.p-field');
          if (!parentField) break;
          topWrap = parentField;
        }
        targetWraps = [fieldWrap];
        if (topWrap !== fieldWrap) targetWraps.push(topWrap);
      }
    }
    const wraps = targetWraps || Array.from(document.querySelectorAll('#sheet-body .p-field[data-path]'));
    wraps.forEach((wrap) => proRefreshFieldChrome(wrap, pkg, schema, dirtyKeys));
    document.querySelectorAll('#sheet-body [data-master-note]').forEach((note) => {
      const feat = note.dataset.masterNote;
      const draft = store.drafts[pkg.id] && store.drafts[pkg.id][feat];
      const hasMaster = (pkg.config_schema || []).some((s) => s.key === 'enabled' && s.kind === 'bool');
      note.hidden = !(hasMaster && draft && draft.enabled === false);
    });
    proUpdateConfigDirtyUi(pkg.id);
    proRenderSaveBar();
    if ((store.cfgQuery || store.cfgDirtyOnly) && (!targetWraps || store.cfgDirtyOnly)) proApplyConfigFilter(pkg.id);
  }

  function proUpdateHumanAndPreview(el, value) {
    const fw = el.closest('[data-feature]');
    if (!el.dataset.feature && fw) el.dataset.feature = fw.dataset.feature || '';
    const path = el.dataset.pp || '';
    const humanBox = path ? document.querySelector('[data-human-for="' + CSS.escape(path) + '"]') : null;
    if (humanBox) {
      const wrapper = el.closest('.p-field');
      const sc = wrapper ? schemaFieldByPath(el.dataset.feature, JSON.parse(path)) : null;
      const h = sc ? proHumanDuration(sc, value) : '';
      humanBox.textContent = h;
      humanBox.hidden = !h;
    }
    if (el.dataset.kind === 'string' || el.dataset.pkind === 'string' || el.dataset.kind === 'text') {
      const wrapper = el.closest('[data-path]');
      if (wrapper) {
        const sc = schemaFieldByPath(el.dataset.feature, JSON.parse(wrapper.dataset.path));
        if (sc) proRefreshTplPreview(sc, JSON.parse(wrapper.dataset.path), el.value, wrapper);
      }
    }
  }
  function schemaFieldByPath(feature, path) {
    const pkg = store.data && (store.data.plugins || []).find((p) => p.id === feature);
    const top = pkg && (pkg.config_schema || []).find((s) => s.key === path[0]);
    if (!top) return { key: path[0], kind: 'string', default: '', label: path[0] };
    if (path.length === 1) return top;
    const draft = store.drafts[feature] && store.drafts[feature][feature];
    const cur = getCurrentDraftVal(feature, path);
    return proSubSchema(path.slice(0, -1), path[path.length - 1], cur, top, feature);
  }
  function getCurrentDraftVal(feature, path) {
    const s = store.sheet;
    if (!s || s.type !== 'plugin') return undefined;
    const draft = (store.drafts[s.id] || {})[feature];
    return proGetPath(draft, path);
  }

  function updateDraft(el) {
    if (!store.sheet || store.sheet.type !== 'plugin') return;
    const kind = el.dataset.kind;
    if (kind === 'widget-sync') return;
    const pkgId = store.sheet.id;
    const feature = el.dataset.feature, key = el.dataset.key;
    const draft = store.drafts[pkgId] && store.drafts[pkgId][feature];
    if (!draft) return;
    const errKey = pkgId + ':' + feature + ':' + key;
    if (!store.fieldErrors) store.fieldErrors = {};
    let value;
    if (kind === 'bool') value = el.checked;
    else if (kind === 'int') {
      const n = parseInt(el.value, 10);
      if (!Number.isFinite(n)) { el.classList.add('error'); store.fieldErrors[errKey] = '需要整数'; proShowInlineFieldError(el, '需要整数'); return; }
      value = n;
    } else if (kind === 'float') {
      const n = parseFloat(el.value);
      if (!Number.isFinite(n)) { el.classList.add('error'); store.fieldErrors[errKey] = '需要数字'; proShowInlineFieldError(el, '需要数字'); return; }
      value = n;
    } else if (kind === 'secret') {
      if (el.value === '') return;
      value = el.value;
    } else if (kind === 'list' || kind === 'table') {
      try { value = JSON.parse(el.value); } catch { el.classList.add('error'); store.fieldErrors[errKey] = '格式不正确'; return; }
    } else value = el.value;
    draft[key] = value;
    el.classList.remove('error');
    delete store.fieldErrors[errKey];
    proShowInlineFieldError(el, '');
    proUpdateHumanAndPreview(el, value);
    proRefreshChrome(el);
  }
  function proShowInlineFieldError(el, msg) {
    const wrap = el.closest('.p-field') || el.parentElement;
    const slot = wrap && wrap.querySelector('.field-error-slot');
    if (slot) {
      const html = msg ? '<div class="field-error" role="alert">' + esc(msg) + '</div>' : '';
      if (slot.innerHTML !== html) slot.innerHTML = html;
    }
  }
  function proHandleSubInput(el) {
    if (!store.sheet || store.sheet.type !== 'plugin') return;
    const pkgId = store.sheet.id;
    const featWrap = el.closest('[data-feature]');
    const feature = el.dataset.feature || (featWrap && featWrap.dataset.feature) || '';
    const draft = store.drafts[pkgId] && store.drafts[pkgId][feature];
    if (!draft) return;
    let path = null;
    try {
      if (el.dataset.pp) path = JSON.parse(el.dataset.pp);
      else if (el.dataset.pObjpath) path = JSON.parse(el.dataset.pObjpath);
    } catch { return; }
    if (!path) return;
    const pk = el.dataset.pkind || el.dataset.kind || 'string';
    let val;
    if (pk === 'bool') val = el.checked;
    else if (pk === 'int') {
      const n = parseInt(el.value, 10);
      if (!Number.isFinite(n)) { el.classList.add('error'); proShowInlineFieldError(el, '请输入整数'); return; }
      val = n;
    } else if (pk === 'float') {
      const n = parseFloat(el.value);
      if (!Number.isFinite(n)) { el.classList.add('error'); proShowInlineFieldError(el, '请输入数字'); return; }
      val = n;
    } else if (pk === 'tri') {
      if (el.value === '') { proDelPath(draft, path); el.classList.remove('error'); proRefreshChrome(el); return; }
      val = el.value === 'true';
    } else if (pk === 'opt-string') {
      val = el.value;
      if (val.trim() === '') { proDelPath(draft, path); proRefreshChrome(el); return; }
    } else if (pk === 'time') {
      val = proNormTimeInput(el.value, el.dataset.timeSec === '1');
      if (val === null) return;
      proSetPath(draft, path, val);
      proRefreshChrome(el);
      return;
    } else if (pk === 'secret') {
      val = el.value;
      // 嵌套 secret（如 providers 里的 api_key）支持清空为 ""；顶层 secret 留空不改
      if (path.length === 1 && val === '') return;
    } else val = el.value;
    proSetPath(draft, path, val);
    el.classList.remove('error');
    if (path.length >= 1) {
      delete store.fieldErrors[pkgId + ':' + feature + ':' + path[0]];
      proShowInlineFieldError(el, '');
    }
    proUpdateHumanAndPreview(el, val);
    proRefreshChrome(el);
  }

  function proDiffSummaryHtml(pkg, featureId) {
    const f = (pkg.features || []).find((x) => x.id === featureId);
    const draft = (store.drafts[pkg.id] || {})[featureId] || {};
    const baseMap = store.draftBase && store.draftBase[pkg.id];
    const orig = (baseMap && baseMap[featureId] !== undefined) ? baseMap[featureId] : ((f && f.config) || {});
    const schema = pkg.config_schema || [];
    const keys = Array.from(new Set(Object.keys(orig).concat(Object.keys(draft))));
    const changed = keys.filter((k) => proStable(orig[k]) !== proStable(draft[k]));
    const fmtVal = (v, key) => {
      if (typeof v === 'boolean') return v ? '开启' : '关闭';
      if (key && /secret|key|token|cookie|password/i.test(key) && typeof v === 'string' && v.length > 8 && v !== '********') return v.slice(0, 3) + '…（已脱敏）';
      if (v === undefined) return '（未设置）';
      if (v === '' ) return '（空）';
      if (Array.isArray(v)) return v.length ? (v.slice(0, 3).map((x) => typeof x === 'object' ? (x.match || x.name || x.id || x.group || '项') : String(x)).join('、') + (v.length > 3 ? ' 等 ' + v.length + ' 项' : '')) : '空列表';
      if (typeof v === 'object') return v === null ? '空' : ('{' + Object.keys(v).slice(0, 4).join('、') + (Object.keys(v).length > 4 ? '…' : '') + '}（' + Object.keys(v).length + ' 项）');
      return String(v);
    };
    return { changed, html: changed.map((k) => {
      const fld = schema.find((s) => s.key === k);
      const label = fld ? proFieldLabel(fld) : k;
      return '<div class="kv-row" style="grid-template-columns:minmax(80px,32%) 1fr"><div class="kv-key">' + esc(label) + '</div><div class="kv-val"><div style="color:var(--md-on-surface-variant);text-decoration:line-through">' + esc(fmtVal(orig[k], k)) + '</div><div style="font-weight:700">→ ' + esc(fmtVal(draft[k], k)) + '</div></div></div>';
    }).join('') };
  }

  async function proSaveOneFeature(pkg, featureId, opts = {}) {
    const draft = store.drafts[pkg.id] && store.drafts[pkg.id][featureId];
    if (!draft) return { ok: false, message: '草稿不存在' };
    const schema = pkg.config_schema || [];
    if (!store.fieldErrors) store.fieldErrors = {};
    const prefix = pkg.id + ':' + featureId + ':';
    let bad = false;
    const working = proClone(draft);
    for (const field of schema) {
      const key = field.key, val = working[key], errKey = pkg.id + ':' + featureId + ':' + key;
      if (field.required && (val === undefined || val === null || val === '')) { store.fieldErrors[errKey] = '必填项，请填写'; bad = true; continue; }
      if (field.kind === 'list' || field.kind === 'table') {
        if (field.kind === 'list' && !Array.isArray(val)) { store.fieldErrors[errKey] = '需要列表'; bad = true; continue; }
        if (field.kind === 'table' && (typeof val !== 'object' || val === null || Array.isArray(val))) { store.fieldErrors[errKey] = '需要键值表'; bad = true; continue; }
      }
      if (field.kind === 'int' || field.kind === 'float') {
        const n = Number(val);
        if (!Number.isFinite(n)) { store.fieldErrors[errKey] = '需要数字'; bad = true; continue; }
        if (field.min !== undefined && field.min !== null && n < field.min) { store.fieldErrors[errKey] = '不能小于 ' + field.min; bad = true; continue; }
        if (field.max !== undefined && field.max !== null && n > field.max) { store.fieldErrors[errKey] = '不能大于 ' + field.max; bad = true; continue; }
      }
    }
    // 清理空规则与空 key 行，避免无效数据写入
    if (Array.isArray(working.rules)) working.rules = working.rules.filter((r) => typeof r === 'string' ? r.trim() !== '' : !!(r && String(r.match || r.keyword || '').trim()));
    if (featureId === 'live_remind' && Array.isArray(working.targets)) {
      for (let i = 0; i < working.targets.length; i++) {
        const t = working.targets[i];
        if (!t || !String(t.group || '').trim()) { store.fieldErrors[prefix + 'targets'] = '第 ' + (i + 1) + ' 个推送群未填群号'; bad = true; continue; }
        const sts = Array.isArray(t.streamers) ? t.streamers.filter((s) => s && String(s.rid || '').trim()) : [];
        if (!sts.length) { store.fieldErrors[prefix + 'targets'] = '第 ' + (i + 1) + ' 个目标至少要填 1 个主播（直播间号/抖音号），留空不监控'; bad = true; }
        else working.targets[i] = { group: String(t.group).trim(), streamers: sts.map((s) => { const o = { rid: String(s.rid).trim() }; if (s.name && String(s.name).trim()) o.name = String(s.name).trim(); return o; }) };
      }
    }
    for (const k of Object.keys(store.fieldErrors)) if (k.startsWith(prefix)) bad = true;
    if (bad) return { ok: false, message: '请先修正标出的字段' };
    const replaceKeys = [];
    for (const k of Object.keys(working)) {
      const v = working[k];
      if (Array.isArray(v) || (v && typeof v === 'object')) replaceKeys.push(k);
    }
    const before = proClone(((pkg.features || []).find((x) => x.id === featureId) || {}).config || {});
    const res = await api('/api/plugins/' + encodeURIComponent(featureId) + '/config', { method: 'POST', body: { config: working, replace_keys: replaceKeys } });
    if (!res.ok) {
      for (const err of (res.report && res.report.errors) || []) store.fieldErrors[pkg.id + ':' + featureId + ':' + err.key] = err.message;
      return { ok: false, message: '配置校验未通过，未保存' };
    }
    return { ok: true, before, submitted: proClone(working) };
  }

  async function proSaveFeatures(pkg, featureIds, opts = {}) {
    const prev = PRO.saveChain || Promise.resolve();
    const task = async () => {
      PRO.draftSaving = true; setBusy(1);
      try {
      let savedAny = false;
      const beforeMap = {};
      const submittedMap = {};
      for (const fid of featureIds) {
        const ks = proFeatureDirtyKeys(pkg, fid);
        if (!opts.force && !ks.length) continue;
        const r = await proSaveOneFeature(pkg, fid, opts);
        if (!r.ok) {
          renderSheetPreserve();
          const firstErrKey = Object.keys(store.fieldErrors || {}).find((k) => k.startsWith(pkg.id + ':' + fid + ':'));
          toast(r.message + (firstErrKey ? '：' + store.fieldErrors[firstErrKey] : ''), true);
          proScrollToFirstError();
          return;
        }
        savedAny = true;
        beforeMap[fid] = r.before;
        submittedMap[fid] = r.submitted;
      }
      if (!savedAny && !opts.force) { toast('没有需要保存的修改'); return; }
      const data = await refresh(true);
      const freshPkg = data && data.plugins.find((p) => p.id === pkg.id);
      if (freshPkg) {
        for (const f of freshPkg.features || []) {
          if (!store.drafts[pkg.id]) store.drafts[pkg.id] = {};
          if (!store.draftBase) store.draftBase = {};
          if (!store.draftBase[pkg.id]) store.draftBase[pkg.id] = {};
          const fresh = proDraftConfig(freshPkg, f);
          store.draftBase[pkg.id][f.id] = proClone(fresh);
          const sub = submittedMap[f.id];
          const cur = store.drafts[pkg.id][f.id];
          if (!cur || !sub) { store.drafts[pkg.id][f.id] = fresh; continue; }
          // 乐观合并：保存/刷新期间用户又改过的键保留为新草稿（保持未保存标记），其余键同步为服务端已存值
          const merged = fresh;
          for (const k of Array.from(new Set(Object.keys(cur).concat(Object.keys(fresh))))) {
            const untouched = proStable(cur[k]) === proStable(sub[k]);
            if (!untouched) {
              if (cur[k] === undefined) delete merged[k]; else merged[k] = proClone(cur[k]);
            }
          }
          store.drafts[pkg.id][f.id] = merged;
        }
      }
      if (store.sheet && store.sheet.type === 'plugin' && store.sheet.id === pkg.id) renderSheetPreserve();
      if (savedAny) {
        PRO.lastSavedBefore = beforeMap;
        toast(opts.toastMsg || '配置已保存并热加载', false, {
          actionLabel: '撤销',
          duration: 8000,
          onAction: async () => {
            setBusy(1);
            try {
              // 重新读取当前最新配置再回写本次改动键的旧值，避免覆盖其他并发修改
              for (const fid of featureIds) {
                const curDraft = (freshPkg && freshPkg.features.find((x) => x.id === fid) || {}).config;
                void curDraft;
                const origF = (pkg.features || []).find((x) => x.id === fid);
                const snap = (beforeMap && beforeMap[fid]) || (origF && origF.config) || {};
                const rk = Object.keys(snap).filter((k) => Array.isArray(snap[k]) || (snap[k] && typeof snap[k] === 'object'));
                await api('/api/plugins/' + encodeURIComponent(fid) + '/config', { method: 'POST', body: { config: snap, replace_keys: rk } });
              }
              const d2 = await refresh(true);
              const fp2 = d2 && d2.plugins.find((p) => p.id === pkg.id);
              if (fp2) for (const f of fp2.features || []) {
                const mergedCfg = proDraftConfig(fp2, f);
                store.drafts[pkg.id][f.id] = proClone(mergedCfg);
                if (!store.draftBase) store.draftBase = {};
                if (!store.draftBase[pkg.id]) store.draftBase[pkg.id] = {};
                store.draftBase[pkg.id][f.id] = proClone(mergedCfg);
              }
              if (store.sheet && store.sheet.type === 'plugin' && store.sheet.id === pkg.id) renderSheetPreserve();
              toast('已撤销刚才的配置保存');
            } catch (err) { toast('撤销失败：' + (err.message || err), true); }
            finally { setBusy(-1); }
          },
        });
      }
    } catch (err) {
      toast('保存失败：' + (err.message || err), true);
      } finally { PRO.draftSaving = false; setBusy(-1); }
    };
    const run = prev.then(task, task);
    PRO.saveChain = run.then(() => {}, () => {});
    return run;
  }
  async function proSyncConfigField(pkgId, feature, key, btn) {
    if (!store.sheet || store.sheet.type !== 'plugin') return;
    const pkg = store.data && store.data.plugins.find((p) => p.id === pkgId);
    const field = pkg && (pkg.config_schema || []).find((f) => f.key === key);
    if (!pkg || !field) return;
    const meta = proSyncSourceMeta(field);
    if (!meta) return;
    if (PRO.syncBusy) return;
    PRO.syncBusy = pkgId + ':' + key;
    const prevHtml = btn ? btn.innerHTML : '';
    if (btn) { btn.disabled = true; btn.classList.add('is-busy'); btn.innerHTML = workspace.svg('refresh') + '<span>同步中…</span>'; }
    try {
      const res = await api('/api/plugins/' + encodeURIComponent(pkgId) + '/config/sync-field', { method: 'POST', body: { feature, key } });
      const draft = store.drafts[pkgId] && store.drafts[pkgId][feature];
      const base = store.draftBase && store.draftBase[pkgId] && store.draftBase[pkgId][feature];
      if (draft) draft[key] = '********';
      if (base) base[key] = '********';
      const feat = (pkg.features || []).find((x) => x.id === feature);
      if (feat) { if (!feat.config || typeof feat.config !== 'object') feat.config = {}; feat.config[key] = '********'; }
      if (store.fieldErrors) delete store.fieldErrors[pkgId + ':' + feature + ':' + key];
      if (store.sheet && store.sheet.type === 'plugin' && store.sheet.id === pkgId) {
        proRerenderFieldWrapper(pkgId, feature, [key]);
        proRefreshChrome();
      }
      toast((res && res.message) || ('已从「' + meta.srcName + '」同步并保存'), false);
      if (res && res.changed === false && store.sheet && store.sheet.type === 'plugin' && store.sheet.id === pkgId) {
        const next = document.querySelector('#sheet-body .p-field[data-feature="' + CSS.escape(feature) + '"][data-path="' + CSS.escape(JSON.stringify([key])) + '"] .p-sync-btn');
        if (next) { next.classList.add('is-ok'); setTimeout(() => next.classList.remove('is-ok'), 1200); }
      }
    } catch (err) {
      if (btn) { btn.disabled = false; btn.classList.remove('is-busy'); btn.innerHTML = prevHtml; }
      toast((err && err.message) || String(err), true);
    } finally {
      PRO.syncBusy = '';
    }
  }

  function proScrollToFirstError() {
    setTimeout(() => {
      const el = document.querySelector('#sheet-body .field-error');
      if (el) el.scrollIntoView({ block: 'center', behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
    }, 60);
  }

  // 插件内指令筛选：只切 hidden，保焦点与滚动（V1 filterCommands 融合）
  function proFilterPluginCommands(inputEl) {
    const box = inputEl.closest('.cmd-filter-box');
    if (!box) return;
    const q = inputEl.value || '';
    const terms = proTerms(q);
    const items = Array.from(box.querySelectorAll('.cmd-item'));
    let shown = 0;
    for (const it of items) {
      const hay = it.querySelector('.cmd-top code')?.textContent || '';
      const txt = it.textContent || '';
      const on = proMatchTerms(hay + ' ' + txt, terms);
      it.hidden = !on;
      if (on) shown += 1;
    }
    const cnt = box.querySelector('[data-cmd-count]');
    if (cnt) cnt.textContent = q.trim() ? ('匹配 ' + shown + ' / ' + items.length + ' 条') : ('共 ' + items.length + ' 条');
    const empty = box.querySelector('[data-cmd-empty]');
    if (empty) empty.hidden = shown !== 0;
  }

  /* ==================== UI Pro：插件详情、面板与防撤回工作台 ==================== */
  function renderField(pkgId, feature, field, value, origValue) {
    return proRenderField(pkgId, feature, field, value, origValue, [field.key]);
  }
  function proGroupFieldsBySection(fields) {
    const order = [], map = new Map();
    for (const f of fields) {
      const sec = (f.section && String(f.section).trim()) || '常用设置';
      if (!map.has(sec)) { map.set(sec, []); order.push(sec); }
      map.get(sec).push(f);
    }
    return order.map((sec) => ({ sec, items: map.get(sec) }));
  }
  function proFieldIsWide(pkgId, feature, f, draft) {
    const wt = proWidgetType(f, draft ? draft[f.key] : undefined, feature);
    return ['chips', 'choice-chips', 'groups', 'users', 'targets', 'live-targets', 'time-list', 'rules', 'obj-list', 'kv-override', 'sub-object', 'urls', 'templates', 'text', 'secret'].includes(wt) || f.kind === 'list' || f.kind === 'table' || f.kind === 'text';
  }
  function proRenderFeatureFields(pkgId, feature, fields, draft, orig) {
    // 统一网格：宽字段独占整行，窄字段在宽屏双列对齐，窄屏单列自然阅读
    const rows = fields.map((f) => {
      const isWide = proFieldIsWide(pkgId, feature, f, draft);
      return proRenderField(pkgId, feature, f, draft ? draft[f.key] : undefined, orig ? orig[f.key] : undefined, [f.key], isWide ? 'is-wide' : '');
    }).join('');
    return '<div class="cfg-fields">' + rows + '</div>';
  }
  function proCfgGroupHtml(pkgId, feature, g, sectionId, draft, orig, advanced) {
    const hasMaster = g.items.some((x) => x.key === 'enabled' && x.kind === 'bool');
    const only = g.items.length === 1 ? g.items[0] : null;
    const onlyWt = only ? proWidgetType(only, draft ? draft[only.key] : undefined, feature) : '';
    const objectGroup = !advanced && !!only && ['sub-object', 'kv-override'].includes(onlyWt);
    const masterNote = (!advanced && hasMaster && g.items.some((x) => x.key !== 'enabled'))
      ? '<div class="p-master-off-note" data-master-note="' + esc(feature) + '" hidden>总开关当前关闭：以下设置会保留但暂不生效，开启总开关后自动按这里的配置运行。</div>'
      : '';
    return '<section class="cfg-group' + (advanced ? ' is-adv' : '') + (objectGroup ? ' is-object-group' : '') + '" id="' + esc(sectionId) + '" data-cfg-section="' + esc(sectionId) + '">' +
      '<header class="cfg-group-head"><div class="cfg-group-title"><h3>' + esc(g.sec) + '</h3>' +
      '<span class="cfg-group-count" data-cfg-count>' + g.items.length + ' 项</span>' +
      '<span class="cfg-group-dirty" data-cfg-group-dirty hidden></span></div></header>' +
      masterNote + proRenderFeatureFields(pkgId, feature, g.items, draft, orig) + '</section>';
  }
  function renderPluginSheet(pkg) {
    const drafts = store.drafts[pkg.id] || {};
    const entries = (store.data.catalog || []).filter((e) => e.id === pkg.id);
    const update = entries.length && newerEntry(entries[0], pkg) ? entries[0] : null;
    const panels = pkg.panels || [];
    const configPanel = pluginConfigPanel(pkg);
    const hasSchema = (pkg.config_schema || []).length > 0;
    let primary = '';
    if (configPanel) primary = '<button type="button" class="tonal-btn primary" data-action="open-panel" data-id="' + esc(pkg.id) + '" data-panel="' + esc(configPanel.id) + '">打开' + esc(configPanel.title || '设置面板') + '</button>';
    else if (pkg.id === 'ambient') primary = '<button type="button" class="tonal-btn primary" data-action="go-ambient">打开角色与记录</button>';
    else if (pkg.id === 'oai') primary = '<button type="button" class="tonal-btn primary" data-action="go-oai">打开 AI 供应商</button>';
    else if (panels.length === 1) primary = '<button type="button" class="tonal-btn primary" data-action="open-panel" data-id="' + esc(pkg.id) + '" data-panel="' + esc(panels[0].id) + '">打开' + esc(panels[0].title || '面板') + '</button>';
    else if (hasSchema) primary = '<button type="button" class="tonal-btn primary" data-action="sheet-jump" data-target="sec-config">跳到配置</button>';
    else if (panels.length > 1) primary = '<button type="button" class="tonal-btn primary" data-action="sheet-jump" data-target="sec-panels">查看面板</button>';
    else primary = '<button type="button" class="tonal-btn primary" data-action="sheet-jump" data-target="sec-commands">查看指令</button>';
    let html = '<div class="plugin-hero"><div class="plugin-hero-top"><div class="plugin-hero-head"><div class="card-title"><span class="chip section-chip">' + esc(sectionLabel(pluginSection(pkg))) + '</span><span class="chip outline">v' + esc(pkg.version) + '</span>' + (pkg.pinned ? '<span class="chip warn">已锁版</span>' : '') + (update ? '<span class="chip warn">可更新到 v' + esc(update.version) + '</span>' : '') + '</div><p class="card-sub">' + esc(pkg.tagline || pkg.summary || '') + '</p></div>';
    html += '<div class="detail-actions plugin-actions">' + primary + (update ? '<button type="button" class="tonal-btn" data-action="update-one" data-id="' + esc(pkg.id) + '">更新到 v' + esc(update.version) + '</button>' : '') + '</div></div>';
    html += '<div class="feature-toggle-list">';
    for (const f of pkg.features || []) {
      html += '<label class="feature-toggle"><span class="feature-toggle-text"><b>' + esc(pkg.features.length > 1 ? (f.id + ' · ' + (f.enabled ? '已启用' : '已停用')) : '启用这个功能') + '</b><small>' + (f.running ? '正在运行' : '按需启动，空闲休眠') + ' · 关闭后保留数据</small></span><span class="switch"><input type="checkbox" data-action="toggle-feature" data-feature="' + esc(f.id) + '" ' + (f.enabled ? 'checked' : '') + ' aria-label="启用 ' + esc(f.id) + '"><span class="track"></span><span class="thumb"></span></span></label>';
    }
    html += '</div></div>';
    const navBtns = [['sec-config', configPanel ? '设置面板' : '配置']];
    if ((pkg.commands || []).length) navBtns.push(['sec-commands', '指令 ' + pkg.commands.length]);
    if ((pkg.panels || []).length) navBtns.push(['sec-panels', '面板 ' + pkg.panels.length]);
    if (pkg.help_text || (pkg.permissions || []).length) navBtns.push(['sec-about', '说明']);
    html += '<div class="cfg-nav" role="navigation" aria-label="详情内快速跳转"><span class="cfg-nav-label">快速跳到</span>' + navBtns.map(([id, label], i) =>
      '<button type="button" class="cfg-nav-btn' + (i === 0 ? ' active' : '') + '" data-action="sheet-jump" data-target="' + id + '">' + esc(label) + '</button>').join('') + '</div>';

    if (pkg.id === 'ambient') {
      html += '<div class="banner-card"><div class="label">人设、语感与世界记录在专页管理</div><div class="hint">四个 .md 人设文件、群规与近期搭话记录已集中到「角色与记录」专页；下方配置搭话门槛、开启群与模型参数。</div>' +
        '<div class="card-actions"><button type="button" class="tonal-btn primary" data-action="go-ambient" style="min-height:44px">打开角色与记录专页</button></div></div>';
    } else if (pkg.id === 'oai') {
      html += '<div class="banner-card"><div class="label">供应商密钥与 AI 房间在专页管理</div><div class="hint">添加接口密钥、拉取模型列表、测试延迟与 AI 房间对话都在「AI 供应商」专页；下方配置全局默认模型、绘画与上下文参数。</div>' +
        '<div class="card-actions"><button type="button" class="tonal-btn primary" data-action="go-oai" style="min-height:44px">打开 AI 供应商专页</button></div></div>';
    }

    html += '<div id="sec-config"></div>';
    if (configPanel) {
      html += '<div class="banner-card panel-config-hub"><div class="panel-hub-icon">' + workspace.svg('gear') + '</div>' +
        '<div class="panel-hub-copy"><div class="label">配置与运行都在「' + esc(configPanel.title || pkg.display_name) + '」</div>' +
        '<div class="hint">站点连接、订阅组与接收人、报告时间、纸单与打印包都集中在专用面板里维护；这里不再重复显示同一份配置表单，避免两处设置不一致。</div></div>' +
        '<div class="card-actions"><button type="button" class="tonal-btn primary" data-action="open-panel" data-id="' + esc(pkg.id) + '" data-panel="' + esc(configPanel.id) + '" style="min-height:44px">打开' + esc(configPanel.title || '专用面板') + '</button>' +
        '</div></div>';
    }
    for (const f of pkg.features || []) {
      if (configPanel) break;
      const schema = pkg.config_schema || [];
      const draft = drafts[f.id] || proSchemaMergedConfig(schema, f.config || {});
      const orig = proSchemaMergedConfig(schema, f.config || {});
      const normal = schema.filter((field) => !field.advanced);
      const advanced = schema.filter((field) => field.advanced);
      const known = new Set(schema.map((field) => field.key));
      const legacyHidden = new Set(pkg.id === 'welcome' ? ['welcome_text','farewell_text','verify_enabled','verify_question','verify_answer','verify_timeout_seconds','verify_timeout_action','verify_max_attempts','verify_record_days','verify_record_limit','verify_review_hours','verify_timeout_mute_minutes','approve_enabled','approve_keywords','approve_reject','approve_reject_message'] : []);
      const extraKeys = Object.keys(draft).filter((k) => !known.has(k) && !legacyHidden.has(k));
      const groups = proGroupFieldsBySection(normal);
      const advGroups = proGroupFieldsBySection(advanced);
      const sectionId = (kind, i) => 'cfg-' + f.id + '-' + kind + i;
      const sectionCount = groups.length + (advGroups.length ? 1 : 0);
      html += '<section class="cfg-sec cfg-feature' + (pkg.features.length === 1 ? ' is-single-feature' : '') + '" data-cfg-feature-sec="' + esc(f.id) + '">';
      html += '<div class="cfg-feature-head"><div class="cfg-feature-title">' +
        (pkg.features.length > 1 ? '<h3>' + esc(pkg.display_name) + ' · ' + esc(f.id) + '</h3>' : '') +
        '<span class="sub" data-feature-dirty-badge="' + esc(f.id) + '">' + (f.running ? '运行中' : '休眠待命') + ' · 保存自动热生效</span></div>' +
        '<div class="cfg-feature-meta"><span class="chip">' + schema.length + ' 项设置</span><span class="chip outline">' + sectionCount + ' 个分区</span>' +
        '<span class="chip ' + (f.enabled ? 'on' : 'outline') + '">' + (f.enabled ? '已启用' : '已停用') + '</span></div></div>';
      if ((f.config_errors || []).length) html += '<div class="notice err">' + esc(f.config_errors.join('；')) + '</div>';
      if (pkg.id === 'welcome') html += renderWelcomeGallery(pkg.id, f.id, draft);
      if (schema.length || extraKeys.length) {
        const cfgSections = groups.map((g, i) => ({ id: sectionId('n', i), label: g.sec, count: g.items.length, adv: false }));
        if (advGroups.length) cfgSections.push({ id: sectionId('adv', 0), label: '高级设置', count: advanced.length, adv: true });
        html += '<div id="plugin-config-' + esc(f.id) + '" data-feature-form="' + esc(f.id) + '" class="plugin-editor">';
        html += '<div class="cfg-toolbar" data-cfg-toolbar="' + esc(f.id) + '">' +
          '<div class="cfg-toolbar-row">' +
          '<label class="cfg-search">' + workspace.svg('search') +
          '<input class="input" type="search" data-cfg-search="' + esc(f.id) + '" placeholder="搜索设置项或说明" aria-label="搜索当前配置" value="' + esc(store.cfgQuery || '') + '" autocomplete="off">' +
          '<button type="button" class="cfg-search-clear" data-action="cfg-clear-search" aria-label="清空搜索"' + (store.cfgQuery ? '' : ' hidden') + '>×</button></label>' +
          '<div class="cfg-toolbar-actions">' +
          '<button type="button" class="cfg-dirty-btn' + (store.cfgDirtyOnly ? ' on' : '') + '" data-action="cfg-dirty-only" aria-pressed="' + (!!store.cfgDirtyOnly) + '" title="只看有未保存改动的设置"><span class="cfg-dirty-label">只看已修改</span><span data-cfg-dirty-count>0</span></button>' +
          '<span class="cfg-result-count" data-cfg-result-count>共 ' + schema.length + ' 项</span></div></div>' +
          (cfgSections.length > 1 ? '<div class="cfg-locator" role="navigation" aria-label="配置分区定位" data-cfg-locator="' + esc(f.id) + '">' +
            '<button type="button" class="cfg-locator-top" data-action="cfg-top" title="回到配置顶部" aria-label="回到配置顶部">' + workspace.svg('top') + '<span>顶部</span></button>' +
            '<div class="cfg-locator-track" data-cfg-locator-track>' + cfgSections.map((it, idx) =>
              '<button type="button" class="cfg-locator-link' + (idx === 0 ? ' active' : '') + '" data-action="cfg-jump" data-target="' + esc(it.id) + '" data-cfg-locator-link="' + esc(it.id) + '"' + (idx === 0 ? ' aria-current="true"' : '') + '><i class="cfg-nav-dot" hidden></i><span>' + esc(it.label) + '</span><b>' + it.count + '</b></button>').join('') + '</div></div>' : '') +
          '<div class="cfg-progress-line" aria-hidden="true"><i data-cfg-progress></i></div>' +
          '</div>';
        html += '<div class="cfg-workbench">';
        html += '<aside class="cfg-rail" aria-label="配置分区"><div class="cfg-rail-head"><div class="cfg-rail-title">设置分区</div><button type="button" class="cfg-rail-top" data-action="cfg-top" title="回到配置顶部">' + workspace.svg('top') + '<span>顶部</span></button></div><nav class="cfg-section-nav" data-cfg-nav="' + esc(f.id) + '">';
        cfgSections.forEach((it, idx) => {
          html += '<button type="button" class="cfg-section-link' + (it.adv ? ' is-advanced' : '') + (idx === 0 ? ' active' : '') + '" data-action="cfg-jump" data-target="' + esc(it.id) + '" data-cfg-section-link="' + esc(it.id) + '"' + (idx === 0 ? ' aria-current="true"' : '') + '><span class="cfg-section-name">' + esc(it.label) + '</span><span class="cfg-section-tools"><i class="cfg-nav-dot" hidden></i><span class="cfg-nav-n">' + it.count + '</span></span></button>';
        });
        html += '</nav><div class="cfg-rail-tip">点分区快速定位；配合「只看已修改」核对改动。</div></aside>';
        html += '<div class="cfg-main"><div class="cfg-groups" data-cfg-groups="' + esc(f.id) + '">';
        groups.forEach((g, i) => { html += proCfgGroupHtml(pkg.id, f.id, g, sectionId('n', i), draft, orig, false); });
        html += '</div>';
        if (advGroups.length) {
          const firstAdv = sectionId('adv', 0);
          html += '<details class="adv-fields cfg-advanced" id="cfg-' + esc(f.id) + '-advanced"><summary><span class="cfg-adv-title">高级设置</span><span class="cfg-adv-meta">' + advanced.length + ' 项 · 一般保持默认</span></summary><div class="cfg-adv-body" data-feature-form-advanced="' + esc(f.id) + '">' +
            advGroups.map((g, i) => proCfgGroupHtml(pkg.id, f.id, g, sectionId('adv', i), draft, orig, true)).join('') + '</div></details>';
        }
        if (extraKeys.length) {
          html += '<details class="extra-fields cfg-extra" id="' + esc(sectionId('extra', 0)) + '"><summary>其他保留的配置键 · ' + extraKeys.length + ' 项</summary><p class="hint-inline">这些键不在当前表单模型内，会原样保留。按 JSON 值编辑（例如 true、false、数字或文字加引号），保存时一起写回。</p>' +
            extraKeys.map((key) => '<div class="form-row"><label for="extra-' + esc(f.id) + '-' + esc(key) + '">' + esc(key) + '</label><textarea class="input mono' + (fieldError(pkg.id, f.id, key) ? ' error' : '') + '" id="extra-' + esc(f.id) + '-' + esc(key) + '" rows="2" data-extra data-feature="' + esc(f.id) + '" data-extra-key="' + esc(key) + '">' + esc(pretty(draft[key])) + '</textarea></div>').join('') + '</details>';
        }
        html += '<div class="cfg-empty" data-cfg-empty hidden><b>没有找到匹配的配置项</b><span>换个关键词，或清空搜索 / 关闭「只看已修改」。</span><button type="button" class="tonal-btn outline" data-action="cfg-clear-search">清空筛选</button></div>';
        html += '<div class="form-actions cfg-footer-actions">' +
          '<button type="button" class="tonal-btn primary" data-action="save-config" data-feature="' + esc(f.id) + '">保存配置</button>' +
          '<button type="button" class="tonal-btn outline" data-action="reload-config" data-feature="' + esc(f.id) + '">放弃修改</button>' +
          '<button type="button" class="tonal-btn outline" data-action="reset-config" data-feature="' + esc(f.id) + '">恢复默认</button></div>';
        html += '</div></div></div>';
      } else {
        html += '<div class="p-empty-inline">这个插件没有可修改的参数。</div>';
      }
      html += '</section>';
    }

    if ((pkg.panels || []).length) {
      html += '<div id="sec-panels"></div><div class="section-head"><h2>业务面板</h2><span>' + pkg.panels.length + ' 个</span></div><div class="grid">' + pkg.panels.map((panel) =>
        '<article class="card"><div class="card-main"><h3 class="card-title">' + esc(panel.title || panel.id) + '</h3>' +
        (panel.description ? '<p class="card-sub">' + esc(panel.description) + '</p>' : '') +
        '<div class="card-actions"><button type="button" class="tonal-btn primary" data-action="open-panel" data-id="' + esc(pkg.id) + '" data-panel="' + esc(panel.id) + '" style="min-height:44px">打开面板</button></div></div></article>').join('') + '</div>';
    }

    if ((pkg.commands || []).length) {
      const cmds = pkg.commands;
      html += '<div id="sec-commands"></div><div class="cmd-filter-box section-head" style="display:block">' +
        '<div class="section-head" style="margin-bottom:4px"><h2>指令速查</h2><span data-cmd-count>共 ' + cmds.length + ' 条</span></div>' +
        (cmds.length >= 4 ? '<div class="cmd-tools"><input class="input" type="search" data-cmd-filter placeholder="筛选本插件指令：名字、别名、说明（可多词）" aria-label="筛选本插件指令"></div>' : '') +
        '<div class="cmd-list">' + cmds.map((c) => proRenderCmdItem(c, proPrefixes(), [], false)).join('') + '</div>' +
        '<div class="help-empty" data-cmd-empty hidden>没有匹配的指令</div></div>';
    }

    const prevList = pkg.previous_versions || [];
    const perms = pkg.permissions || [];
    html += '<div id="sec-about"></div><details class="adv-details plugin-manage"><summary>管理与高级信息（锁版、回退、卸载、权限与说明）</summary><div class="adv-body">' +
      (perms.length ? '<div class="perm-block"><div class="perm-title">它会用到这些能力</div><div class="perm-list">' + perms.map((p) => '<span class="perm-item">' + esc(permHuman(p)) + '</span>').join('') + '</div><div class="card-meta" style="margin-top:6px">' + perms.map((p) => '<span class="chip outline">' + esc(p) + '</span>').join('') + '</div></div>' : '') +
      '<div class="card-meta"><span class="chip outline">' + esc(pkg.source || '') + '</span><span class="chip">' + fmtSize(pkg.size) + '</span><span class="chip outline">' + esc(pkg.id) + '</span>' + (pkg.pinned ? '<span class="chip warn">已锁版</span>' : '') + '</div>' +
      '<div class="card-actions"><button type="button" class="mini-btn" data-action="lock-plugin" data-id="' + esc(pkg.id) + '" data-pinned="' + (pkg.pinned ? '0' : '1') + '">' + (pkg.pinned ? '解除锁版' : '锁定版本（跳过自动更新）') + '</button>' +
      (prevList.length ? '<button type="button" class="mini-btn" data-action="rollback-plugin" data-id="' + esc(pkg.id) + '">回退到 v' + esc(prevList[prevList.length - 1]) + '</button>' : '') +
      '<button type="button" class="mini-btn danger" data-action="remove-plugin" data-id="' + esc(pkg.id) + '">卸载</button></div>' +
      (pkg.help_text ? '<ul class="list-plain" style="margin-top:10px">' + String(pkg.help_text).split(/[；;]+/).map((x) => x.trim()).filter((x) => x.length > 2).slice(0, 8).map((l) => '<li>' + esc(l) + '</li>').join('') + '</ul>' : '') +
      ((pkg.requires || []).length ? '<div class="sheet-section-title"><span>依赖</span><span>' + pkg.requires.length + ' 项</span></div><ul class="list-plain">' + pkg.requires.map((r) => '<li><b>' + esc(r.id) + '</b> ' + esc(r.version || '*') + (r.optional ? ' · 可选' : ' · 必需') + '</li>').join('') + '</ul>' : '') +
      '</div></details><p class="hint-inline">卸载只移除插件代码并停用功能；配置与业务数据会保留，之后可从「可获取」重新安装。</p>';
    return html;
  }

  function openPlugin(id, focusConfig, opts = {}) {
    const pkg = store.data && store.data.plugins.find((p) => p.id === id);
    if (!pkg) return;
    touchRecentPlugin(id);
    const prevSheet = store.sheet;
    if (!prevSheet || prevSheet.type !== 'plugin' || prevSheet.id !== id) {
      store.cfgQuery = '';
      store.cfgDirtyOnly = false;
      store._cfgPlugin = id;
      if (PRO.cfgHay) PRO.cfgHay = new WeakMap();
    }
    if (!store.drafts[id]) store.drafts[id] = {};
    if (!store.draftBase) store.draftBase = {};
    if (!store.draftBase[id]) store.draftBase[id] = {};
    for (const f of pkg.features || []) {
      const existing = store.drafts[id][f.id];
      const prevBase = store.draftBase[id][f.id];
      const dirty = existing !== undefined && prevBase !== undefined && proStable(existing) !== proStable(prevBase);
      if (!existing || !dirty || opts.resetDrafts) {
        const mergedCfg = proDraftConfig(pkg, f);
        store.drafts[id][f.id] = proClone(mergedCfg);
        store.draftBase[id][f.id] = proClone(mergedCfg);
      }
    }
    if (store.fieldErrors) {
      for (const k of Object.keys(store.fieldErrors)) if (k.startsWith(id + ':')) delete store.fieldErrors[k];
    }
    store.sheet = { type: 'plugin', id, focusConfig: !!focusConfig };
    store._sheetFresh = true;
    renderSheet(); showSheet();
    proScheduleTargetLabels();
    if (gallerySupported(id)) loadGallery(id);
    if (!opts.fromPop) proSyncUrl({ plugin: id }, true);
    if (focusConfig) {
      const first = pkg.features && pkg.features[0];
      if (first) setTimeout(() => {
        const body = $('#sheet-body'), target = $('#plugin-config-' + CSS.escape(first.id));
        if (!body || !target) return;
        const top = target.getBoundingClientRect().top - body.getBoundingClientRect().top + body.scrollTop;
        body.scrollTo({ top: Math.max(0, top), behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
      }, 110);
    }
  }

  function renderSheet() {
    if (!store.sheet) return;
    const body = $('#sheet-body'), sheetEl = $('#sheet');
    const prevKey = sheetEl.dataset.sheetKey || '';
    const prevTop = body ? body.scrollTop : 0;
    const { type } = store.sheet;
    let key = type, wide = false;
    if (type === 'plugin') {
      const pkg = store.data.plugins.find((p) => p.id === store.sheet.id);
      if (!pkg) { hideSheet(true); return; }
      key += ':' + pkg.id;
      $('#sheet-title').textContent = pkg.display_name;
      $('#sheet-sub').textContent = pkg.id + ' · v' + pkg.version + (pkg.pinned ? ' · 已锁版' : '');
      body.innerHTML = renderPluginSheet(pkg);
      wide = true;
    } else if (type === 'panel') {
      const s = store.sheet;
      const pkg = store.data ? store.data.plugins.find((x) => x.id === s.pkgId) : null;
      const decl = s.decl || (pkg && (pkg.panels || []).find((x) => x.id === s.panelId)) || null;
      key += ':' + s.pkgId + ':' + s.panelId;
      $('#sheet-title').textContent = (decl && decl.title) || s.panelId;
      $('#sheet-sub').textContent = ((pkg && pkg.display_name) || s.pkgId) + ' · 业务面板';
      body.innerHTML = renderPanelSheet(s, decl);
      wide = (s.pkgId === 'anti_recall') || (decl && decl.kind === 'resource');
    } else if (type === 'help') {
      $('#sheet-title').textContent = '帮助与指令';
      $('#sheet-sub').textContent = '前缀 ' + proPrefixes().join(' ') + ' · 点指令或示例一键复制';
      body.innerHTML = renderHelpBody();
      wide = true;
    } else if (type === 'sticker') {
      const s = store.sheet.sticker || {};
      key += ':sticker:' + (s.id || '');
      $('#sheet-title').textContent = '表情详情';
      $('#sheet-sub').textContent = '#' + (s.id || '') + ' · ' + stickerSourceName(s.source);
      body.innerHTML = renderStickerDetail(s);
    } else if (type === 'catalog') {
      const entry = (store.data.catalog || []).find((e) => e.id === store.sheet.id);
      if (!entry) { hideSheet(true); return; }
      key += ':cat:' + entry.id;
      $('#sheet-title').textContent = entry.display_name || entry.id;
      $('#sheet-sub').textContent = '仓库 v' + entry.version + ' · ' + fmtSize(entry.size);
      const _pkg = installedForEntry(entry);
      $('#sheet-sub').textContent = '仓库 v' + entry.version + (_pkg ? ' · 已安装 v' + _pkg.version : ' · 未安装') + ' · ' + fmtSize(entry.size);
      body.innerHTML = catalogDetailHtml(entry);
    }
    sheetEl.classList.toggle('sheet-wide', wide);
    sheetEl.dataset.sheetKey = key;
    if (body) body.scrollTop = (store._sheetFresh || prevKey !== key) ? 0 : prevTop;
    store._sheetFresh = false;
    if (type === 'help') proRenderHelpResultsDom();
    if (type === 'plugin') {
      // 初次渲染立即把 depends 联动与总开关状态同步到 DOM（不改字段值），避免一帧未降级态
      proRefreshChrome();
      proInitCfgNav();
    } else { proRenderSaveBar(); proInitCfgNav(); }
    proScheduleTargetLabels();
  }
  /* ---------- 友好数据渲染（不再倾倒英文键与 JSON） ---------- */
  const PRO_PANEL_LABELS = {
    ok: '结果', enabled: '启用状态', running: '运行状态', version: '版本', count: '数量', message: '提示信息',
    text: '文案内容', welcome_text: '欢迎语效果', farewell_text: '送别语效果', verify_enabled: '入群验证', verify_question: '验证问题',
    targets: '推送目标', rules: '规则列表', config_rules: '表单配置规则', custom_rules: '聊天添加的自定义规则',
    forwarded: '成功转存', missed: '未找到原文', batches: '合并发送批次', last_at: '最近转存时间', last_headline: '最近一条摘要', last_error: '最近错误',
    recent: '最近记录', seen_groups: '已监听到的群', destinations: '当前转存去处', default_note: '默认去处说明',
    uses_default_destination: '使用默认去处', private: '记录私聊撤回', operator_recalls: '记录管理员撤回', self_recalls: '记录本人撤回',
    forward_records: '展开合并转发', ignore_users: '忽略名单', include_media: '转存媒体', retention_minutes: '原文保留分钟数',
    live: '正在直播', nickname: '主播昵称', rid: '直播间号', title: '直播标题/标题', new_items: '新资讯数', sent: '已发送', skipped: '跳过原因',
    errors: '错误详情', cleared: '已清空项', key_set: '密钥已设置', models_count: '模型数量', models: '模型列表', latency_ms: '延迟毫秒',
    providers: '供应商', local_providers: '本地已存供应商', rooms: '房间列表', files: '文件', world: '世界状态', chats: '会话记录',
    stickers: '表情库', management_groups: '群管白名单', scan_enabled: '定时扫群', reflect_enabled: '自动复盘', learning_enabled: '风格学习',
  };
  function proLabelForDataKey(k) {
    if (PRO_PANEL_LABELS[k]) return PRO_PANEL_LABELS[k];
    if (store.data) {
      for (const p of store.data.plugins || []) {
        const f = (p.config_schema || []).find((x) => x.key === k);
        if (f && f.label && f.label !== f.key && !/^[a-z0-9_]+$/.test(f.label)) return f.label;
      }
    }
    return proHumanizeKey(k);
  }
  function proFmtScalar(v, key) {
    if (v === null || v === undefined || v === '') return '—';
    if (typeof v === 'boolean') return v ? '开启 / 是' : '关闭 / 否';
    if (typeof v === 'number') {
      if ((key === 'last_at' || /_at$/.test(key) || key === 'ts' || key === 'time') && v > 100000000) return cnTime(v > 1e12 ? v : v, v > 1e12);
      return Number.isInteger(v) ? String(v) : String(Math.round(v * 1000) / 1000);
    }
    return String(v);
  }
  function proFriendlyValue(v, key, depth) {
    const d = depth || 0;
    if (Array.isArray(v)) {
      if (!v.length) return '<span class="panel-muted">空</span>';
      if (v.every((x) => x === null || typeof x !== 'object')) {
        const items = v.slice(0, 20).map((x) => '<span class="chip">' + esc(key && (key === 'targets') ? proTargetSyncLabel(String(x)) : proFmtScalar(x, key)) + '</span>').join('');
        const more = v.length > 20 ? '<span class="chip outline">另 ' + (v.length - 20) + ' 项</span>' : '';
        return '<div class="kv-chips">' + items + more + '</div>';
      }
      return '<div>' + v.slice(0, 15).map((item, i) => '<details class="kv-fold"' + (i === 0 && v.length <= 3 ? ' open' : '') + '><summary>' + esc(proItemHeadline(item, i)) + '</summary><div style="margin:6px 0">' + proFriendlyValue(item, key, d + 1) + '</div></details>').join('') + (v.length > 15 ? '<div class="hint-inline">仅显示前 15 项，共 ' + v.length + ' 项</div>' : '') + '</div>';
    }
    if (v && typeof v === 'object') {
      const entries = Object.entries(v).filter(([k]) => !['panel', 'settings', 'raw'].includes(k));
      if (!entries.length) return '<span class="panel-muted">—</span>';
      const rows = entries.map(([k, val]) => '<div class="kv-row"><div class="kv-key">' + esc(proLabelForDataKey(k)) + (proShouldShowKeySub(k, val) ? '<small>' + esc(k) + '</small>' : '') + '</div><div class="kv-val">' + proFriendlyValue(val, k, d + 1) + '</div></div>').join('');
      return '<div class="kv-list">' + rows + '</div>';
    }
    if (typeof v === 'string' && v.length > 120) {
      return '<div style="white-space:pre-wrap;overflow-wrap:anywhere;line-height:1.5">' + esc(v) + '</div>';
    }
    return '<span class="panel-val">' + esc(proFmtScalar(v, key)) + '</span>';
  }
  function proShouldShowKeySub(k, val) {
    // 键名本身对小白不直观时才附小字，减少噪声
    return k.length > 18;
  }
  function proItemHeadline(item, i) {
    if (!item || typeof item !== 'object') return '第 ' + (i + 1) + ' 项';
    const title = item.name || item.nickname || item.title || item.match || item.group || item.group_name || item.user || item.key || item.rid || item.id || '';
    const sub = item.text || item.summary || item.note || item.message || '';
    return ('第 ' + (i + 1) + ' 项' + (title ? ' · ' + String(title).slice(0, 32) : '')) + (sub && sub !== title ? ' · ' + String(sub).slice(0, 36) : '');
  }
  function renderDataValue(v) { return proFriendlyValue(v, '', 0); }
  function renderPanelData(data) {
    if (data === null || data === undefined) return '<div class="empty compact">暂无返回数据</div>';
    if (Array.isArray(data)) return data.length ? proFriendlyValue(data, 'list', 0) : '<div class="empty compact">暂无记录</div>';
    if (typeof data === 'object') {
      const entries = Object.entries(data).filter(([k]) => k !== 'panel');
      if (!entries.length) return '<div class="empty compact">暂无返回数据</div>';
      return '<div class="kv-list">' + entries.map(([k, v]) => '<div class="kv-row"><div class="kv-key">' + esc(proLabelForDataKey(k)) + '</div><div class="kv-val">' + proFriendlyValue(v, k, 0) + '</div></div>').join('') + '</div>';
    }
    return '<div class="kv-list"><div class="kv-row"><div class="kv-key">结果</div><div class="kv-val">' + proFriendlyValue(data, '', 0) + '</div></div></div>';
  }
  function renderActionResult(r) {
    if (!r) return '';
    if (!r.ok) {
      return '<div class="action-result err" role="status" aria-live="polite"><div class="result-head">未完成' + (r.label ? '：' + esc(r.label) : '') + '</div><div class="p-desc" style="color:inherit">' + esc(r.message || '操作未成功，请查看提示原因') + '</div></div>';
    }
    const value = r.value === undefined ? {} : r.value;
    if (value && typeof value === 'object' && (typeof value.text === 'string' || typeof value.welcome_text === 'string') && (value.welcome_text !== undefined || value.farewell_text !== undefined || value.verify_question !== undefined)) {
      const main = value.welcome_text || value.text || '';
      const fare = value.farewell_text || '';
      return '<div class="action-result ok" role="status" aria-live="polite"><div class="result-head">文案预览（未发送进群）</div>' +
        (main ? '<div class="tpl-preview" style="margin-top:8px">' + esc(main) + '</div>' : '<div class="p-empty-inline">欢迎文字为空</div>') +
        (fare ? '<div class="tpl-preview-label" style="margin-top:8px">送别语预览</div><div class="tpl-preview">' + esc(fare) + '</div>' : '') + '</div>';
    }
    const empty = value === null || value === undefined || (typeof value === 'object' && !Object.keys(value).length);
    return '<div class="action-result ok" role="status" aria-live="polite"><div class="result-head">' + esc(r.heading || ('已完成：' + (r.label || '操作'))) + '</div>' + (empty ? '<div class="p-empty-inline">已执行，无额外返回内容</div>' : '<div style="margin-top:6px">' + renderPanelData(value) + '</div>') + '</div>';
  }

  /* ---------- 通用面板渲染（专用插件走专属工作台） ---------- */
  const PRO_HIDE_GENERIC_ACTIONS = new Set(['save_file', 'reset_file', 'sticker_delete', 'room_detail', 'room_save', 'room_delete', 'room_clear', 'save_rule', 'toggle_rule', 'delete_rule', 'restore_rule', 'save_settings', 'inbox_clear', 'confirm_kick', 'plan_kick', 'warn', 'auto_run']);
  // 动作参数提示模板（只在用户填好后执行）
  const PRO_ACTION_PARAMS = {
    probe: [{ key: 'rid', label: '直播间号 / 抖音号', placeholder: '输入直播间号，如 12345678' }],
    test_send: [{ key: 'group', label: '群号（可选，留空取第一个目标）', placeholder: '留空用默认目标' }],
    run_slot_now: [{ key: 'slot', label: '要生成的定时档', type: 'select', options: [['daily', '日报'], ['weekly', '周报'], ['monthly', '月报'], ['hot_topics', '热点榜']], defaultValue: 'daily' }],
  };
  // 会往真实群/私聊发送消息或清空关键去重状态的动作：即使 manifest 未标 confirm 也必须弹确认
  const PRO_SEND_ACTIONS = new Set(['digest_now', 'report_now', 'poll_now', 'test_send', 'test_phone', 'scan']);
  const PRO_WARN_CLEAR_ACTIONS = new Set(['reset_seen', 'clear_all', 'clear_cache_all']);

  function renderPanelSheet(s, decl) {
    if (s.pkgId === 'anti_recall') return proRenderRecallWorkbench(s, decl);
    const pkg = store.data && store.data.plugins.find((x) => x.id === s.pkgId);
    const cfgFeat = pkg && (pkg.features || [])[0];
    const configPanel = pluginConfigPanel(pkg);
    const managesConfig = !!(configPanel && configPanel.id === s.panelId);
    let html = '<div class="detail-actions"><button type="button" class="mini-btn" data-action="panel-back" data-id="' + esc(s.pkgId) + '" aria-label="返回插件详情">‹ 返回插件</button>';
    if (decl && decl.kind !== 'resource') html += '<button type="button" class="mini-btn" data-action="panel-reload" aria-label="刷新面板数据">刷新</button>';
    if (cfgFeat && (pkg.config_schema || []).length && !managesConfig) html += '<button type="button" class="mini-btn primary" data-action="open-plugin-config" data-id="' + esc(s.pkgId) + '" aria-label="编辑 ' + esc(pkg.display_name) + ' 配置">中文设置</button>';
    html += '</div>';
    if (s.actionResult) html += renderActionResult(s.actionResult);
    if (decl && decl.kind === 'resource') {
      if (decl.description && !managesConfig) html += '<p class="card-sub">' + esc(decl.description) + '</p>';
      const src = '/api/plugins/' + encodeURIComponent(s.pkgId) + '/panel/' + encodeURIComponent(s.panelId) + '/page?t=' + encodeURIComponent(token);
      const frameStyle = managesConfig ? 'height:min(80dvh,860px);min-height:560px;width:100%;border:0;border-radius:16px;background:var(--md-surface)' : 'min-height:64vh;width:100%;border:0;border-radius:16px;background:var(--md-surface)';
      html += '<iframe class="panel-frame' + (managesConfig ? ' panel-frame-config' : '') + '" src="' + esc(src) + '" sandbox="allow-scripts allow-forms" referrerpolicy="no-referrer" title="' + esc((decl.title || s.panelId) + ' 资源面板') + '" style="' + frameStyle + '"></iframe>';
      html += '<div class="card-actions" style="margin-top:8px"><a class="tonal-btn outline" style="min-height:44px;display:inline-flex;align-items:center;text-decoration:none" href="' + esc(src) + '" target="_blank" rel="noopener">在新页面打开' + (managesConfig ? '设置面板' : '面板') + '（大屏更好点）</a></div>';
      return html;
    }
    if (s.loading && s.data === null) return html + '<div class="empty compact">正在读取面板数据…</div>';
    if (s.error) return html + '<div class="empty compact"><strong>读取面板失败</strong><p>' + esc(s.error) + '</p><button type="button" class="tonal-btn" data-action="panel-reload" style="min-height:44px">重试</button></div>';

    const d = (s.data && typeof s.data === 'object') ? s.data : {};
    if (s.pkgId === 'ambient') {
      html += '<div class="banner-card" style="background:var(--md-surface-container)"><div class="label">角色与搭话记录</div><div class="hint">人设文件、群规、世界状态与搭话明细已做成更易读的专属编辑页。</div>' +
        '<div class="card-actions"><button type="button" class="tonal-btn primary" data-action="go-ambient" style="min-height:44px">进入「角色与记录」专页</button></div></div>';
    } else if (s.pkgId === 'oai') {
      html += '<div class="banner-card" style="background:var(--md-surface-container)"><div class="label">模型供应商与 AI 房间</div><div class="hint">供应商密钥、模型拉取、测速与房间管理请前往「AI 供应商」专页操作。</div>' +
        '<div class="card-actions"><button type="button" class="tonal-btn primary" data-action="go-oai" style="min-height:44px">进入「AI 供应商」专页</button></div></div>';
    }
    if (decl && decl.description && !['ambient', 'oai'].includes(s.pkgId)) html += '<p class="card-sub">' + esc(decl.description) + '</p>';

    // 状态摘要：优先展示简明概览，不倾倒全部内部状态
    const skipKeys = new Set(['panel']);
    const entries = Object.entries(d).filter(([k]) => !skipKeys.has(k) && !(s.pkgId === 'ambient' && ['files', 'world', 'chats', 'stickers'].includes(k)) && !(s.pkgId === 'oai' && ['local_providers'].includes(k)));
    if (entries.length) {
      html += '<div class="section-head"><h2>当前状态</h2><span>实时读取</span></div>' + renderPanelData(d);
      if (s.pkgId === 'keyword_guard' && Array.isArray(d.custom_rules) && d.custom_rules.length) {
        // renderPanelData 已渲染 custom_rules 列表；额外补一句明确说明避免误解
        html += '<p class="hint-inline">带「聊天添加」来源的规则由群内指令维护，不在表单里覆盖；在群里发「违禁词 删除 词」可移除。</p>';
      }
    } else {
      html += '<div class="kv-list"><div class="kv-row"><div class="kv-key">状态</div><div class="kv-val">暂无额外运行数据</div></div></div>';
    }

    // 操作按钮：只画当前通用面板能正确执行的操作（不画无参必然失败的半成品按钮）
    const allActions = ((decl && decl.actions) || []).filter((a) => String(a.label || '').trim());
    const actions = allActions.filter((a) => !PRO_HIDE_GENERIC_ACTIONS.has(a.id) && !(s.pkgId === 'lurker' && ['scan'].includes(a.id) && false));
    if (actions.length) {
      html += '<div class="section-head"><h2>可用操作</h2><span>' + actions.length + ' 项</span></div>';
      const paramForms = actions.filter((a) => PRO_ACTION_PARAMS[a.id]);
      const plain = actions.filter((a) => !PRO_ACTION_PARAMS[a.id]);
      if (plain.length) {
        html += '<div class="detail-actions">' + plain.map((act) => {
          const cls = act.dangerous ? 'tonal-btn danger' : 'tonal-btn';
          return '<button type="button" class="' + cls + '" style="min-height:44px" data-action="panel-run" data-panel-action="' + esc(act.id) + '" aria-label="' + esc(act.label || act.id) + '">' + esc(act.label || act.id) + '</button>';
        }).join('') + '</div>';
      }
      for (const act of paramForms) {
        const spec = PRO_ACTION_PARAMS[act.id];
        const actKey = esc(act.id);
        html += '<div class="cfg-sec" style="margin-top:6px"><div class="p-sec-head"><div><h3 style="font-size:.875rem">' + esc(act.label || act.id) + '</h3></div></div>' +
          spec.map((p) => {
            if (p.type === 'select') {
              return '<div class="p-field"><div class="p-mini-lab">' + esc(p.label) + '</div><select class="input" data-act-param="' + esc(p.key) + '" data-for-act="' + actKey + '">' + p.options.map(([v, l]) => '<option value="' + esc(v) + '">' + esc(l) + '</option>').join('') + '</select></div>';
            }
            return '<div class="p-field"><div class="p-mini-lab">' + esc(p.label) + '</div><input class="input" type="text" data-act-param="' + esc(p.key) + '" data-for-act="' + actKey + '" placeholder="' + esc(p.placeholder || '') + '"></div>';
          }).join('') +
          '<div class="card-actions"><button type="button" class="tonal-btn ' + (act.dangerous || PRO_SEND_ACTIONS.has(act.id) ? 'danger' : 'primary') + '" style="min-height:44px" data-action="panel-run-with-params" data-panel-action="' + actKey + '">' + esc(act.label || act.id) + '</button></div></div>';
      }
      if (PRO_HIDE_GENERIC_ACTIONS.size && allActions.length > actions.length) {
        html += '<p class="hint-inline">与具体配置/房间绑定的操作已并入上方中文设置或对应专页，避免无参数误执行。</p>';
      }
      const pending = s.pendingAction ? allActions.find((a) => a.id === s.pendingAction) : null;
      if (pending) {
        html += '<div class="confirm-box" role="group" aria-label="确认操作"><div class="label">确认执行：' + esc(pending.label || pending.id) + '</div>' +
          '<p class="card-sub">' + esc(pending.confirm || proActionConfirmReason(pending, s)) + '</p>' +
          '<div class="card-actions"><button type="button" class="tonal-btn danger" style="min-height:44px" data-action="panel-confirm" data-panel-action="' + esc(pending.id) + '">确认执行</button>' +
          '<button type="button" class="tonal-btn outline" style="min-height:44px" data-action="panel-cancel-confirm">取消</button></div></div>';
      }
    }
    return html;
  }
  function proActionConfirmReason(act, s) {
    if (PRO_SEND_ACTIONS.has(act.id) || /发送|推送|试发|提醒/.test(act.label || '')) {
      const f = s && store.data ? (store.data.plugins.find((p) => p.id === s.pkgId) || {}).features?.[0] : null;
      const tCount = f && Array.isArray(f.config && f.config.targets) ? f.config.targets.length : 0;
      return '这个动作会立即向已配置的推送目标发送消息' + (tCount ? '（当前配置 ' + tCount + ' 个目标）' : '') + '，确认现在执行？';
    }
    if (act.id === 'reset_seen') return '清空去重记录后，最近已经推送过的资讯可能会被当作新内容再次推送。确认清空？';
    return act.dangerous ? '这是需要谨慎的操作，执行后可能立即生效或不可直接撤销。确认继续？' : '确认现在执行「' + (act.label || act.id) + '」？';
  }
  function proActionNeedsConfirm(act, s) {
    if (!act) return false;
    if (String(act.confirm || '').trim() !== '' || act.dangerous) return true;
    if (PRO_SEND_ACTIONS.has(act.id) || PRO_WARN_CLEAR_ACTIONS.has(act.id)) return true;
    return /试发|推送|立即发送/.test(act.label || '') && !/不发送|预览/.test(act.label || '');
  }

  function proPanelFeature(pkg) {
    const features = (pkg && pkg.features) || [];
    return features.find((f) => f.id === pkg.id) || features[0] || null;
  }
  function proPanelGate(pkg, decl, panelId) {
    const feature = proPanelFeature(pkg);
    const label = (decl && decl.title) || '工作台';
    confirmDialog({
      title: '「' + (pkg.display_name || pkg.id) + '」尚未开启',
      body: '「' + label + '」依赖插件运行。开启「' + (pkg.display_name || pkg.id) + '」后才能进入，已保存的配置与数据会保留。',
      confirmLabel: '启用并进入', cancelLabel: '暂不', extraLabel: '去设置', danger: false,
    }).then(async (choice) => {
      if (!choice) return;
      if (choice === 'extra') { openPlugin(pkg.id, true); return; }
      setBusy(1);
      try {
        await api('/api/plugins/' + encodeURIComponent(feature ? feature.id : pkg.id) + '/enable', { method: 'POST', body: { enabled: true } });
        if (feature) feature.enabled = true;
        await refresh(true).catch(() => {});
        const freshPkg = store.data && store.data.plugins.find((p) => p.id === pkg.id);
        const freshFeat = proPanelFeature(freshPkg);
        if (freshFeat) freshFeat.enabled = true;
        toast('已开启「' + (pkg.display_name || pkg.id) + '」');
        openPanel(pkg.id, panelId, { afterEnable: true, skipGate: true });
      } catch (err) { toast('启用失败：' + (err.message || err), true); }
      finally { setBusy(-1); }
    });
  }
  function openPanel(pkgId, panelId, opts = {}) {
    const pkg = store.data && store.data.plugins.find((x) => x.id === pkgId);
    if (!pkg) return false;
    const decl = (pkg.panels || []).find((x) => x.id === panelId) || null;
    const feature = proPanelFeature(pkg);
    if (feature && !feature.enabled && !opts.skipGate) {
      if (opts.fromPop) {
        toast('「' + (pkg.display_name || pkg.id) + '」尚未开启，已打开插件设置页', true);
        openPlugin(pkgId, true, { fromPop: true });
        proSyncUrl({ plugin: pkgId }, false);
        return false;
      }
      if (!opts.afterEnable) proPanelGate(pkg, decl, panelId);
      return false;
    }
    if (decl) touchRecentPlugin(pkgId, { panel: panelId });
    const sheet = { type: 'panel', pkgId, panelId, decl, data: null, loading: true, error: '', resource: (decl && decl.resource) || null, pendingAction: null, confirmText: '', actionResult: null, actionParams: {} };
    store.sheet = sheet;
    store.panelSeq += 1;
    store._sheetFresh = true;
    renderSheet(); showSheet();
    if (!opts.fromPop) proSyncUrl({ plugin: pkgId, panel: panelId }, true);
    loadPanelData(sheet);
    return true;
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
  async function runPanelAction(actionId, confirmText, extraParams) {
    const s = store.sheet;
    if (!s || s.type !== 'panel') return;
    const act = ((s.decl && s.decl.actions) || []).find((a) => a.id === actionId);
    const label = (act && (act.label || act.id)) || actionId;
    const params = extraParams || {};
    setBusy(1);
    s.actionResult = null; s.pendingAction = null; s.confirmText = '';
    renderSheet();
    try {
      const body = { confirm: confirmText !== undefined && confirmText !== '' ? confirmText : ((act && act.confirm) || ''), params };
      const res = await api('/api/plugins/' + encodeURIComponent(s.pkgId) + '/panel/' + encodeURIComponent(s.panelId) + '/action/' + encodeURIComponent(actionId), { method: 'POST', body });
      if (store.sheet !== s) { setBusy(-1); return; }
      const val = res.result !== undefined ? res.result : res;
      const okInner = res.action_ok !== undefined ? !!res.action_ok : !(val && typeof val === 'object' && val.ok === false);
      const failMsg = (val && typeof val === 'object') ? (val.message || val.error || (Array.isArray(val.errors) && val.errors.length ? val.errors.join('；') : '') || val.reason || '') : '';
      s.actionResult = okInner ? { ok: true, label, value: val } : { ok: false, label, message: failMsg || '插件返回未成功' };
      if (okInner) toast('已完成：' + label); else toast('未完成：' + label + (failMsg ? '（' + String(failMsg).slice(0, 40) + '）' : ''), true);
      await loadPanelData(s);
    } catch (e) {
      if (store.sheet === s) {
        s.actionResult = { ok: false, label, message: e.message || String(e) };
        renderSheet();
      }
      toast('动作失败：' + label, true);
    } finally { setBusy(-1); }
  }

  async function proTriggerPanelAction(actionId, extraParams) {
    const s = store.sheet;
    if (!s || s.type !== 'panel') return;
    const act = ((s.decl && s.decl.actions) || []).find((a) => a.id === actionId);
    if (!act) return;
    const params = extraParams || {};
    if (PRO_ACTION_PARAMS[actionId]) {
      for (const p of PRO_ACTION_PARAMS[actionId]) {
        if (params[p.key] === undefined || params[p.key] === null || String(params[p.key]).trim() === '') {
          if (p.defaultValue !== undefined) params[p.key] = p.defaultValue;
          else if (!p.label.includes('可选')) { toast('请先填写「' + p.label + '」', true); const inp = document.querySelector('[data-act-param="' + p.key + '"][data-for-act="' + actionId + '"]'); if (inp) inp.focus(); return; }
        }
      }
    }
    if (proActionNeedsConfirm(act, s)) {
      const reason = act.confirm ? act.confirm : proActionConfirmReason(act, s);
      const ok = await confirmDialog({ title: act.label || actionId, body: reason, confirmLabel: '确认执行', cancelLabel: '取消', danger: !!act.dangerous || PRO_SEND_ACTIONS.has(actionId) });
      if (!ok) return;
      await runPanelAction(actionId, act.confirm || '已确认', params);
      return;
    }
    await runPanelAction(actionId, '', params);
  }

  /* ---------- 防撤回专属工作台 ---------- */
  function proRenderRecallWorkbench(s, decl) {
    let html = '<div class="detail-actions"><button type="button" class="mini-btn" data-action="panel-back" data-id="' + esc(s.pkgId) + '">‹ 返回插件</button>' +
      '<button type="button" class="mini-btn" data-action="panel-reload">刷新数据</button>' +
      '<button type="button" class="mini-btn primary" data-action="open-plugin-config" data-id="anti_recall">全部防撤回设置</button></div>';
    if (s.actionResult) html += renderActionResult(s.actionResult);
    if (s.loading && s.data === null) {
      return html + '<div class="kv-list"><div class="kv-row"><div class="kv-key">状态</div><div class="kv-val">正在读取防撤回运行数据…</div></div></div>';
    }
    if (s.error) {
      return html + '<div class="kv-list"><div class="kv-row"><div class="kv-key">读取状态</div><div class="kv-val">' + esc(s.error) + '</div></div></div>' +
        '<div class="card-actions"><button type="button" class="tonal-btn" data-action="panel-reload" style="min-height:44px">重试</button></div>';
    }
    const d = s.data || {};
    const pkg = store.data && store.data.plugins.find((p) => p.id === 'anti_recall');
    const f = pkg && (pkg.features || [])[0];
    const featureEnabled = f ? !!f.enabled : true;
    const cfgOn = d.enabled !== false;
    const stateText = (featureEnabled && cfgOn) ? '开启中（实时拦截撤回事件）' : (!featureEnabled ? '插件功能已被宿主停用' : '插件内部开关已关闭');
    const t = d.tally || {};
    const dests = Array.isArray(d.destinations) ? d.destinations : [];
    const fCfg = (f && f.config) || {};
    const targetsArr = Array.isArray(fCfg.targets) ? fCfg.targets.map(String) : [];

    // 顶部摘要 kv-list（同时满足面板审计可识别结构）
    html += '<div class="kv-list">' +
      '<div class="kv-row"><div class="kv-key">运行状态</div><div class="kv-val"><span class="chip ' + (featureEnabled && cfgOn ? 'ok' : 'outline') + '">' + esc(stateText) + '</span></div></div>' +
      '<div class="kv-row"><div class="kv-key">转存去处</div><div class="kv-val">' + (d.uses_default_destination ? ('默认去处 · ' + esc(d.default_note || '号主自己的私聊')) : (dests.length + ' 个已指定去处')) + '</div></div>' +
      '<div class="kv-row"><div class="kv-key">转存统计</div><div class="kv-val">已转存 ' + Number(t.forwarded || 0) + ' 次 · 合并发送 ' + Number(t.batches || 0) + ' 批 · 未命中原文 ' + Number(t.missed || 0) + ' 次</div></div>' +
      '<div class="kv-row"><div class="kv-key">原文缓存</div><div class="kv-val">保留 ' + esc(d.retention_minutes || 120) + ' 分钟 · 忽略 ' + ((d.ignore_users || []).length) + ' 人</div></div></div>';

    if (d.uses_default_destination) {
      html += '<div class="p-inline-warn" style="color:var(--md-on-surface-variant);font-weight:500">当前未指定去处：撤回记录将发去默认私聊（QQ 发给你自己、微信发文件传输助手）。下方可一键指定或挑人。</div>';
    }

    // 去处列表与即时操作
    html += '<div class="cfg-sec"><div class="p-sec-head"><div><h3>转存去处（发到哪里）</h3><div class="sub">改动直接写入配置并立即生效，不经草稿</div></div></div>';
    const effectiveList = targetsArr.length ? targetsArr : dests.map((x) => (x.platform ? x.platform : 'red') + ':' + (x.kind || 'private') + ':' + (x.channel_id || ''));
    if (effectiveList.length && targetsArr.length) {
      html += '<div class="p-target-list">' + effectiveList.map((raw, i) => {
        const tp = proParseTargetJs(raw, 'red');
        const key = tp ? ('t:' + tp.norm) : '';
        return '<div class="p-target-row"><span class="p-kind-badge ' + (tp && tp.kind === 'private' ? 'p' : 'g') + '">' + (tp && tp.kind === 'private' ? '私' : '群') + '</span>' +
          '<div class="p-target-main"><div class="p-t-title" data-tlabel="' + esc(key || raw) + '">' + esc(proTargetSyncLabel(raw, 'red')) + '</div><div class="p-t-sub">' + esc(raw) + '</div></div>' +
          '<button type="button" class="p-icon-btn" data-action="recall-remove-target" data-idx="' + i + '" aria-label="移除此去处" title="移除此去处">×</button></div>';
      }).join('') + '</div>';
    } else {
      html += '<div class="p-empty-inline">' + (d.uses_default_destination ? '当前走默认私聊（未手动指定目标）。' : '按下方当前解析去处投递。') + '</div>';
      if (dests.length) html += '<div class="kv-chips" style="margin-bottom:8px">' + dests.map((x) => '<span class="chip outline">' + esc(x.label || (x.kind + ' ' + x.channel_id)) + '</span>').join('') + '</div>';
    }
    html += '<div class="p-quick-bar"><button type="button" class="tonal-btn primary" data-action="open-picker" data-mode="targets" data-target-kind="targets" data-pick-apply="recall" style="min-height:44px">+ 挑群 / 挑人添加</button>' +
      '<button type="button" class="tonal-btn outline" data-action="pro-validate-recall-dests" style="min-height:44px">检测去处可达性</button></div>' +
      proSelfQuickButtonsHtml(targetsArr.map(String)).replace(/data-action="pro-add-self-target"/g, 'data-action="recall-add-self-target"') +
      '<div class="p-add-row"><input class="input" type="text" data-recall-target-input placeholder="手动填去处：群号 / private:QQ号 / 平台:private:ID" aria-label="手动输入转存去处">' +
      '<button type="button" class="tonal-btn outline" data-action="recall-add-manual-target" style="min-height:44px">添加去处</button></div></div>';

    // 常用开关（即时生效）
    const switches = [
      ['private', '记录私聊里的撤回', '关闭后只记录群里的撤回'],
      ['operator_recalls', '管理员/群管撤回也记录', '关闭后只记录普通成员撤回'],
      ['self_recalls', '号主自己撤回也记录', '开启后你亲手撤回的消息也会转存一份'],
      ['include_media', '转存原图与媒体文件', '图片/语音/视频先存本机，撤回后重新发出'],
      ['forward_records', '合并转发连内容一起还原', '关闭时只发文字版聊天记录摘要'],
    ];
    html += '<div class="cfg-sec"><div class="p-sec-head"><div><h3>常用策略开关</h3><div class="sub">拨动即保存，无需再点保存按钮</div></div></div>';
    for (const [k, title, sub] of switches) {
      const on = !!d[k];
      html += '<div class="switch-row" style="border-bottom:1px dashed color-mix(in srgb, var(--md-outline-variant) 35%, transparent)"><div><div class="label">' + esc(title) + '</div><div class="hint">' + esc(sub) + '</div></div>' +
        '<label class="switch"><input type="checkbox" data-recall-key="' + k + '"' + (on ? ' checked' : '') + ' aria-label="' + esc(title) + '"><span class="track"></span><span class="thumb"></span></label></div>';
    }
    html += '</div>';

    // 试发与最近记录
    const testAct = ((decl && decl.actions) || []).find((a) => a.id === 'test_send');
    const clearAct = ((decl && decl.actions) || []).find((a) => a.id === 'clear_recent');
    html += '<div class="cfg-sec"><div class="p-sec-head"><div><h3>试发与最近转存</h3><div class="sub">最近记录保留最新 50 条摘要</div></div></div>';
    const recent = Array.isArray(d.recent) ? d.recent : [];
    if (recent.length) {
      html += '<div class="kv-list">' + recent.slice(0, 12).map((r) => {
        const title = r.name || r.user || r.user_name || r.author || '撤回记录';
        const where = r.group_name || r.chat_name || r.location || '';
        const txt = r.text || r.summary || r.headline || r.message || (typeof r === 'string' ? r : '媒体/记录');
        const at = r.at || r.ts || r.time || r.created_at || 0;
        return '<div class="kv-row" style="grid-template-columns:1fr"><div class="kv-val"><b>' + esc(String(title).slice(0, 40)) + '</b> <span class="hint-inline">' + (where ? esc(String(where)) + ' · ' : '') + (at ? esc(cnTime(at)) : '') + '</span><div style="margin-top:3px;white-space:pre-wrap;overflow-wrap:anywhere">' + esc(String(txt).slice(0, 140)) + '</div></div></div>';
      }).join('') + '</div>';
    } else {
      html += '<div class="p-empty-inline">还没有新的转存记录（可点下方试发一条确认投递正常）。</div>';
    }
    html += '<div class="detail-actions" style="margin-bottom:0">' +
      (testAct ? '<button type="button" class="tonal-btn primary" data-action="panel-run" data-panel-action="test_send" style="min-height:44px">向当前去处试发一条</button>' : '') +
      (clearAct ? '<button type="button" class="tonal-btn outline" data-action="panel-run" data-panel-action="clear_recent" style="min-height:44px">清空最近记录</button>' : '') +
      '<button type="button" class="tonal-btn outline" data-action="panel-run" data-panel-action="test_send" style="min-height:44px;display:none" aria-hidden="true" tabindex="-1">.</button></div></div>';
    // 确保至少存在一个可见的 panel-run 按钮供自动化识别（上面的 test_send / clear_recent 已是可见按钮）
    return html.replace('<button type="button" class="tonal-btn outline" data-action="panel-run" data-panel-action="test_send" style="min-height:44px;display:none" aria-hidden="true" tabindex="-1">.</button>', '');
  }

  async function proRecallSavePatch(patch, replaceKeys, msg) {
    const body = { config: patch };
    if (replaceKeys && replaceKeys.length) body.replace_keys = replaceKeys;
    const res = await api('/api/plugins/anti_recall/config', { method: 'POST', body });
    if (!res.ok) throw new Error('配置校验未通过');
    await refresh(true);
    if (store.sheet && store.sheet.type === 'panel' && store.sheet.pkgId === 'anti_recall') {
      await loadPanelData(store.sheet);
    } else if (store.sheet) renderSheet();
    if (msg) toast(msg, false);
  }

  /* ---------- 目标名称与可达性解析（只读接口，不发消息） ---------- */
  function proScheduleTargetLabels() {
    clearTimeout(PRO._tlTimer);
    PRO._tlTimer = setTimeout(proRunTargetLabels, 160);
  }
  async function proRunTargetLabels() {
    if (!store.sheet || (store.sheet.type !== 'plugin' && store.sheet.type !== 'panel')) return;
    const nodes = Array.from(document.querySelectorAll('#sheet-body [data-tlabel]')).filter((n) => n.dataset.tlabel);
    const wantedKeys = [];
    for (const n of nodes) {
      const k = n.dataset.tlabel;
      if (!k.startsWith('t:') || PRO.tLabels.has(k)) continue;
      if (!wantedKeys.includes(k)) wantedKeys.push(k);
      if (wantedKeys.length >= 20) break;
    }
    const inputs = [];
    const labelKeysPerInput = new Map();
    for (const k of wantedKeys) {
      const raw = k.slice(2);
      const tp = proParseTargetJs(raw);
      if (!tp) continue;
      const sendStr = raw;
      if (!inputs.includes(sendStr)) inputs.push(sendStr);
      const arr = labelKeysPerInput.get(sendStr) || [];
      arr.push(k);
      labelKeysPerInput.set(sendStr, arr);
    }
    if (!inputs.length) return;
    try {
      const res = await api('/api/targets/validate', { method: 'POST', body: { targets: inputs.slice(0, 20) } });
      const results = Array.isArray(res.results) ? res.results : [];
      results.forEach((r, i) => {
        const inputStr = inputs[i];
        const ks = labelKeysPerInput.get(inputStr) || [];
        for (const k of ks) {
          const tp = proParseTargetJs(inputStr);
          if (r.label) PRO.tLabels.set(k, String(r.label).replace(/（[^）]*\d{4,}[^）]*）$/, '').trim() || r.label);
          else if (tp) PRO.tLabels.set(k, (tp.kind === 'private' ? '私聊 ' : '群 ') + tp.peer);
          PRO.tStatus.set(k, { ok: !!r.ok, reason: r.reason || '', self: !!(r.label && r.label.includes('你自己')) });
        }
      });
      document.querySelectorAll('#sheet-body [data-tlabel]').forEach((n) => {
        const k = n.dataset.tlabel;
        if (PRO.tLabels.has(k) && n.textContent !== PRO.tLabels.get(k)) n.textContent = PRO.tLabels.get(k);
      });
      document.querySelectorAll('#sheet-body [data-tstatus]').forEach((n) => {
        const k = n.dataset.tstatus;
        const st = PRO.tStatus.get(k);
        if (st) {
          const cls = 'p-t-status ' + (st.ok ? 'ok' : 'bad');
          if (n.className !== cls) n.className = cls;
          const txt = st.ok ? (st.self ? '✓ 可达（你自己）' : '✓ 可达') : ('不可达：' + (st.reason || '').slice(0, 32));
          if (n.textContent !== txt) n.textContent = txt;
        }
      });
    } catch {}
  }

  async function proValidateTargetsList(list, onDone) {
    if (!Array.isArray(list) || !list.length) { toast('当前列表为空，先添加目标再检测', true); return; }
    setBusy(1);
    try {
      const res = await api('/api/targets/validate', { method: 'POST', body: { targets: list.slice(0, 20) } });
      let okN = 0, badList = [];
      (res.results || []).forEach((r, i) => {
        if (r.ok) okN += 1; else badList.push(r.reason || list[i]);
        const tp = proParseTargetJs(String(list[i]), 'red');
        if (tp) {
          const k = 't:' + tp.norm;
          if (r.label) PRO.tLabels.set(k, r.label);
          PRO.tStatus.set(k, { ok: !!r.ok, reason: r.reason || '' });
        }
      });
      toast('可达性检测（只读未发消息）：' + okN + '/' + (res.results || []).length + ' 可达' + (badList.length ? '；' + badList[0] : ''), badList.length > 0);
      if (onDone) onDone();
      else if (store.sheet) renderSheetPreserve();
    } catch (e) { toast('检测失败：' + (e.message || e), true); }
    finally { setBusy(-1); }
  }

  /* ==================== UI Pro：Snackbar、确认框与选择器 ==================== */
  function proToastDismiss() {
    const el = $('#toast');
    clearTimeout(PRO.toastTimer);
    if (el) el.classList.remove('show');
    PRO.toastAction = null;
  }
  function proToastSchedule(ms) {
    const el = $('#toast');
    clearTimeout(PRO.toastTimer);
    PRO.toastRemain = ms;
    PRO.toastEndAt = Date.now() + ms;
    PRO.toastTimer = setTimeout(proToastDismiss, ms);
  }
  function toast(message, isError = false, opts = {}) {
    const el = $('#toast');
    if (!el) return;
    const msg = String(message == null ? '' : message);
    const actionLabel = opts.actionLabel || '';
    PRO.toastAction = typeof opts.onAction === 'function' ? opts.onAction : null;
    el.innerHTML = '<span class="toast-text">' + esc(msg) + '</span>' + (actionLabel ? '<button type="button" class="toast-act" data-toast-act="1">' + esc(actionLabel) + '</button>' : '');
    el.className = 'toast show' + (isError ? ' err' : '');
    const dur = opts.duration || (actionLabel ? 8000 : (isError ? 5200 : 2800));
    proToastSchedule(dur);
  }
  function confirmDialog({ title, body, confirmLabel = '确认', cancelLabel = '取消', danger = false, summaryHtml = '', extraLabel = '', extraValue = 'extra' } = {}) {
    return new Promise((resolve) => {
      const dialog = $('#confirm-dialog'), scrim = $('#confirm-scrim');
      if (!dialog || !scrim) { resolve(true); return; }
      if (store.confirmResolver) { const prev = store.confirmResolver; store.confirmResolver = null; prev(false); }
      store.confirmResolver = resolve;
      $('#confirm-title').textContent = title || '确认操作';
      const b = $('#confirm-body');
      b.textContent = body || '';
      b.style.whiteSpace = 'pre-line';
      let sum = $('#confirm-summary');
      if (!sum) {
        sum = document.createElement('div');
        sum.id = 'confirm-summary';
        sum.className = 'kv-list';
        b.insertAdjacentElement('afterend', sum);
      }
      sum.innerHTML = summaryHtml || '';
      sum.style.display = summaryHtml ? '' : 'none';
      sum.style.maxHeight = '36dvh';
      sum.style.overflowY = 'auto';
      const ok = $('#confirm-ok'), cancel = $('#confirm-cancel');
      ok.textContent = confirmLabel;
      cancel.textContent = cancelLabel;
      ok.className = 'tonal-btn ' + (danger ? 'danger' : 'primary');
      let extra = $('#confirm-extra');
      if (!extra && ok && ok.parentElement) {
        extra = document.createElement('button');
        extra.id = 'confirm-extra'; extra.type = 'button';
        extra.className = 'tonal-btn outline';
        ok.parentElement.insertBefore(extra, ok);
        extra.addEventListener('click', () => settleConfirm(extra.dataset.value || 'extra'));
      }
      if (extra) {
        extra.textContent = extraLabel || '';
        extra.dataset.value = extraValue;
        extra.hidden = !extraLabel;
        extra.style.display = extraLabel ? '' : 'none';
      }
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

  function showSheet() {
    const sheet = $('#sheet'), scrim = $('#scrim');
    const wasOpen = sheet.classList.contains('open');
    if (!wasOpen) store.focusReturn = document.activeElement;
    sheet.hidden = false; scrim.hidden = false;
    sheet.style.transform = '';
    if (!sheet.hasAttribute('tabindex')) sheet.setAttribute('tabindex', '-1');
    void sheet.offsetHeight;
    sheet.classList.add('open'); scrim.classList.add('show');
    if (store.sheet && store.sheet.type === 'plugin') requestAnimationFrame(() => proScheduleCfgNav(true));
    if (!wasOpen) setTimeout(() => {
      if (!sheet.classList.contains('open')) return;
      if (!sheet.contains(document.activeElement)) { try { sheet.focus({ preventScroll: true }); } catch {} }
    }, 60);
  }

  /* ---------- 选择器弹层 ---------- */
  function proPickerValueForItem(it, targetKind) {
    if (targetKind === 'groups') return String(it.channel_id || it.id || '');
    if (targetKind === 'users') return String(it.id || '');
    const plat = String(it.platform || 'red').toLowerCase() === 'wx' ? 'wechat' : String(it.platform || 'red').toLowerCase();
    const kind = it.kind === 'group' ? 'group' : 'private';
    return String(it.target || (plat + ':' + kind + ':' + (it.channel_id || it.id || '')));
  }
  function proPickerSelKey(it, targetKind) { return proPickerValueForItem(it, targetKind); }
  function proPickerExistingList(opts) {
    if (opts.pickApply === 'recall') {
      const pkg = store.data && store.data.plugins.find((p) => p.id === 'anti_recall');
      const cfg = (pkg && pkg.features && pkg.features[0] && pkg.features[0].config) || {};
      const list = Array.isArray(cfg.targets) ? cfg.targets.map(String) : [];
      if (cfg.target && String(cfg.target).trim()) list.unshift(String(cfg.target).trim());
      return list;
    }
    if (opts.pickApply === 'settings-scope') return scopeListOf(opts.scopeKind || 'blacklist', opts.scopeFeature || '', opts.scopeSide || '');
    const draft = (store.drafts[opts.pkgId] || {})[opts.feature] || {};
    const cur = proGetPath(draft, opts.path);
    if (Array.isArray(cur)) return cur.slice();
    if (cur && typeof cur === 'object') return Object.keys(cur);
    return [];
  }
  function proCurrentListForPicker(opts) { return proPickerExistingList(opts); }
  function proLooseSameValue(a, b, targetKind) {
    const sa = String(a), sb = String(b);
    if (sa === sb) return true;
    if (targetKind === 'sessions' || targetKind === 'scopes') return sameScopeValue(sa, sb);
    if (targetKind === 'targets') {
      const ta = proParseTargetJs(sa), tb = proParseTargetJs(sb);
      if (ta && tb && ta.norm === tb.norm) return true;
    }
    if (targetKind === 'groups') {
      const ca = sa.replace(/^group:/, ''), cb = sb.replace(/^group:/, '');
      if (ca === cb) return true;
    }
    return false;
  }
  function proPickerPlatformList() {
    const out = [{ id: 'red', label: 'QQ' }, { id: 'wechat', label: '微信' }];
    for (const c of ((store.data && store.data.satori && store.data.satori.connections) || [])) {
      const raw = String(c.platform || '').toLowerCase();
      const p = raw === 'wx' ? 'wechat' : (raw === 'qq' ? 'red' : raw);
      if (p && !out.some((x) => x.id === p)) out.push({ id: p, label: proPlatShort(p) });
    }
    return out;
  }
  function proPickerPlatforms() { return proPickerPlatformList(); }
  function proOpenPicker(opts) {
    const modal = $('#picker-modal'), scrim = $('#picker-scrim');
    if (!modal || !scrim) return;
    const mode = opts.mode || 'targets';
    const targetKind = opts.targetKind || (mode === 'groups' ? 'groups' : mode === 'users' ? 'users' : mode === 'sessions' ? 'sessions' : 'targets');
    const initialTab = (mode === 'users') ? 'friends' : 'groups';
    const livePlats = proPickerPlatformList().map((x) => x.id);
    PRO.picker = {
      mode, pkgId: opts.pkgId || (store.sheet && (store.sheet.id || store.sheet.pkgId)) || '',
      feature: opts.feature || '', path: opts.path || null, targetKind,
      pickForKey: !!opts.pickForKey, pickApply: opts.pickApply || '', replaceScalarPath: opts.replaceScalarPath || null,
      scopeKind: opts.scopeKind || '', scopeFeature: opts.scopeFeature || '', scopeSide: opts.scopeSide || '',
      tab: initialTab, platform: '', query: '', items: [], loading: false, note: '', failed: [],
      manualPlat: 'red', manualKind: (targetKind === 'users' ? 'private' : 'group'), manualId: '', manualFocus: !!opts.manualFocus,
      sel: new Map(), returnFocus: document.activeElement, seq: 0,
    };
    const p = PRO.picker;
    if (targetKind === 'sessions' && p.scopeSide === 'white' && p.scopeKind === 'whitelist') p.manualPlat = livePlats.includes('red') ? 'red' : (livePlats[0] || 'red');
    if (mode === 'sessions') {
      $('#picker-title').textContent = '选择会话范围';
      $('#picker-sub').textContent = '按 QQ / 微信筛选或搜索，下方可手动输入；多选后一次加入';
    } else if (mode === 'groups') {
      $('#picker-title').textContent = '挑选群聊';
      $('#picker-sub').textContent = '按名字或号码搜索，支持多选；也可以手动添加群号';
    } else if (mode === 'users') {
      $('#picker-title').textContent = '挑选联系人';
      $('#picker-sub').textContent = '按名字或号码搜索，支持多选；也可以手动输入账号';
    } else {
      $('#picker-title').textContent = '挑选推送目标';
      $('#picker-sub').textContent = '可按群或私聊挑选，支持跨 QQ 与微信；多选后一次加入，也可手动添加';
    }
    modal.hidden = false; scrim.hidden = false;
    modal.style.transform = '';
    void modal.offsetHeight;
    modal.classList.add('open'); scrim.classList.add('show');
    proRenderPickerChrome();
    proLoadPickerItems();
    setTimeout(() => {
      const focusEl = p.manualFocus ? $('#picker-manual-id') : $('#picker-search-input');
      if (focusEl) { try { focusEl.focus({ preventScroll: true }); } catch {} }
    }, 90);
  }
  function proClosePicker() {
    const modal = $('#picker-modal'), scrim = $('#picker-scrim');
    if (!modal || modal.hidden) return;
    modal.classList.remove('open'); scrim.classList.remove('show');
    const back = PRO.picker && PRO.picker.returnFocus;
    PRO.picker = null;
    setTimeout(() => { if (modal && !modal.classList.contains('open')) { modal.hidden = true; scrim.hidden = true; } }, 260);
    if (back && typeof back.focus === 'function' && document.contains(back)) setTimeout(() => { try { back.focus({ preventScroll: true }); } catch {} }, 30);
  }
  function proRenderPickerChrome(focusSel) {
    const p = PRO.picker, body = $('#picker-body');
    if (!p || !body) return;
    const active = document.activeElement;
    const keepId = active && active.id ? active.id : '';
    const keepSel = active && active.selectionStart !== undefined && active.setSelectionRange && /^(picker-manual-id|picker-search-input)$/.test(active.id) ? [active.selectionStart, active.selectionEnd] : null;
    const tabs = p.mode === 'users' ? [['friends', '好友/联系人'], ['recent', '最近私聊']]
      : (p.mode === 'groups' ? [] : [['groups', '群聊'], ['friends', '联系人/私聊'], ['recent', '最近会话']]);
    const plats = proPickerPlatformList();
    const showingPicked = p.pickApply === 'settings-scope' ? true : false;
    let tabsHtml = '';
    if (tabs.length > 1) tabsHtml += '<div class="p-seg picker-seg" role="group" aria-label="会话类型">' + tabs.map(([k, l]) =>
      '<button type="button" class="p-seg-btn' + (p.tab === k ? ' on' : '') + '" data-action="picker-tab" data-tab="' + k + '" aria-pressed="' + (p.tab === k) + '">' + esc(l) + '</button>').join('') + '</div>';
    tabsHtml += '<div class="p-seg picker-seg" role="group" aria-label="适配器平台">' +
      '<button type="button" class="p-seg-btn' + (p.platform === '' ? ' on' : '') + '" data-action="picker-plat" data-plat="" aria-pressed="' + (p.platform === '') + '">全部平台</button>' +
      plats.map((x) => '<button type="button" class="p-seg-btn' + (p.platform === x.id ? ' on' : '') + '" data-action="picker-plat" data-plat="' + esc(x.id) + '" aria-pressed="' + (p.platform === x.id) + '">' + esc(x.label) + '</button>').join('') + '</div>';
    const kindRow = (p.targetKind === 'sessions' || p.targetKind === 'targets') ? '<div class="picker-kind-seg" role="group" aria-label="手动添加类型">' +
      '<button type="button" class="picker-mini-seg' + (p.manualKind === 'group' ? ' on' : '') + '" data-action="picker-manual-kind" data-kind="group" aria-pressed="' + (p.manualKind === 'group') + '">群聊</button>' +
      '<button type="button" class="picker-mini-seg' + (p.manualKind !== 'group' ? ' on' : '') + '" data-action="picker-manual-kind" data-kind="private" aria-pressed="' + (p.manualKind !== 'group') + '">私聊</button></div>' : '';
    const manualHint = p.manualPlat === 'wechat'
      ? (p.manualKind === 'private' ? '输入微信号 / wxid_ 等私聊会话 ID' : '输入微信群 ID（通常以 @chatroom 结尾）')
      : (p.manualKind === 'private' ? '输入 QQ 号作为私聊对象' : '输入 QQ 群号');
    const manualForGroups = p.targetKind === 'groups' || p.targetKind === 'users';
    const manualHtml = '<div class="picker-manual' + (p.manualFocus ? ' focus' : '') + '" id="picker-manual">' +
      '<div class="picker-manual-head"><div><b>手动添加</b><small>' + (manualForGroups ? (p.targetKind === 'groups' ? '可直接输入群号添加到列表' : '可直接输入账号添加到列表') : '先选适配器 QQ 或微信，再输入会话 ID') + '</small></div>' +
      (p.manualFocus ? '<span class="picker-manual-tag">手动模式</span>' : '') + '</div>' +
      (!manualForGroups ? '<div class="picker-manual-plats" role="group" aria-label="选择适配器">' +
        '<button type="button" class="picker-plat-btn' + (p.manualPlat === 'red' ? ' on qq' : '') + '" data-action="picker-manual-plat" data-plat="red" aria-pressed="' + (p.manualPlat === 'red') + '"><span class="picker-plat-glyph">Q</span>QQ</button>' +
        '<button type="button" class="picker-plat-btn' + (p.manualPlat === 'wechat' ? ' on wechat' : '') + '" data-action="picker-manual-plat" data-plat="wechat" aria-pressed="' + (p.manualPlat === 'wechat') + '"><span class="picker-plat-glyph">微</span>微信</button>' +
        '</div>' : '') +
      '<div class="picker-manual-row">' + kindRow +
        '<input class="input" id="picker-manual-id" type="text" autocomplete="off" spellcheck="false" data-picker-manual-input value="' + esc(p.manualId) + '" placeholder="' + esc(manualHint) + '" aria-label="手动输入群号或会话 ID">' +
        '<button type="button" class="tonal-btn primary picker-manual-add" data-action="picker-manual-add">添加</button></div>' +
      '<div class="picker-manual-error" id="picker-manual-error" role="alert" hidden></div>' +
      '<div class="picker-selected-chips" id="picker-selected-chips" aria-live="polite"></div></div>';
    body.innerHTML = '<div class="picker-chrome">' + tabsHtml + manualHtml +
      '<div class="help-search-wrap picker-search-wrap"><input class="input" id="picker-search-input" type="search" data-picker-search placeholder="搜索群名、昵称或号码" autocomplete="off" value="' + esc(p.query) + '" aria-label="搜索可选项">' +
      '<button type="button" class="help-clear" data-action="picker-clear-search" aria-label="清空搜索">×</button></div></div>' +
      '<div id="picker-list" class="picker-list" style="margin-top:8px"><div class="p-empty-inline">正在读取列表…</div></div>';
    proRenderPickerSelected();
    if (keepId) {
      const el = document.getElementById(keepId);
      if (el) { try { el.focus({ preventScroll: true }); if (keepSel && el.setSelectionRange) el.setSelectionRange(keepSel[0], keepSel[1]); } catch {} }
    } else if (p.manualFocus) {
      const el = document.getElementById('picker-manual-id');
      if (el) { try { el.focus({ preventScroll: true }); } catch {} }
    }
  }
  function proPickerItemLabel(it) {
    const id = String(it.id || it.channel_id || '');
    const name = String(it.name || it.nick || '').trim();
    return name && name !== id ? name : id;
  }
  function proRenderPickerSelected() {
    const p = PRO.picker, box = $('#picker-selected-chips');
    if (!p || !box) return;
    if (!p.sel.size) { box.innerHTML = ''; return; }
    box.innerHTML = '<span class="picker-selected-label">已选</span>' + Array.from(p.sel.entries()).map(([key, entry]) => {
      const it = entry.item || {};
      const plat = proPlatShort(it.platform || '');
      return '<span class="picker-selected-chip"><em>' + esc(plat) + '</em>' + esc(proPickerItemLabel(it) || entry.value) +
        '<button type="button" data-action="picker-unselect" data-key="' + esc(key) + '" aria-label="移除已选项">×</button></span>';
    }).join('');
  }
  async function proLoadPickerItems() {
    const p = PRO.picker;
    if (!p) return;
    const seq = ++p.seq;
    const listBox = $('#picker-list');
    if (listBox) listBox.innerHTML = '<div class="p-empty-inline">正在从账号拉取目录…</div>';
    try {
      let action = p.tab;
      if (p.tab === 'recent') action = 'recent';
      const cacheKey = action + '|' + (p.platform || '');
      const cached = PRO.dirCache[cacheKey];
      if (cached && Date.now() - cached.at < 120000) {
        if (!PRO.picker || PRO.picker.seq !== seq) return;
        p.items = cached.items; p.note = cached.note || ''; p.failed = cached.failed || [];
        proRenderPickerList();
        return;
      }
      const qs = '?action=' + encodeURIComponent(action) + '&limit=1000' + (p.platform ? '&platform=' + encodeURIComponent(p.platform) : '');
      const res = await api('/api/directory' + qs);
      if (!PRO.picker || PRO.picker.seq !== seq) return;
      const items = Array.isArray(res.items) ? res.items : [];
      PRO.dirCache[cacheKey] = { at: Date.now(), items, note: res.note || '', failed: res.failed || [] };
      p.items = items; p.note = res.note || ''; p.failed = res.failed || [];
      proRenderPickerList();
    } catch (e) {
      if (!PRO.picker || PRO.picker.seq !== seq) return;
      p.items = [];
      if (listBox) listBox.innerHTML = '<div class="help-empty">读取失败：' + esc(e.message || e) + '<br>你仍可在上方手动输入号码添加。</div>';
    }
  }
  function proRenderPickerList() {
    const p = PRO.picker;
    if (!p) return;
    const listBox = $('#picker-list'), cnt = $('#picker-count');
    if (!listBox) return;
    const existing = proCurrentListForPicker(p);
    const normPlat = (v) => { const s = String(v || '').toLowerCase(); return s === 'wx' ? 'wechat' : (s === 'qq' ? 'red' : s); };
    const filtered = p.items.filter((it) => {
      if (p.platform && normPlat(it.platform) !== p.platform) return false;
      if ((p.mode === 'groups' || p.targetKind === 'groups') && it.kind !== 'group') return false;
      if (p.mode === 'users' && it.kind !== 'private') return false;
      if (p.tab === 'recent' && p.mode === 'users' && it.kind !== 'private') return false;
      if (p.tab === 'recent' && p.mode === 'groups' && it.kind !== 'group') return false;
      if (p.query.trim() && !proMatchTerms([it.name, it.nick, it.id, it.channel_id, it.target, it.platform].join(' '), p.query)) return false;
      return true;
    });
    if (!filtered.length) {
      const emptyHint = p.query.trim() ? '换个关键词试试，或在下方手动输入群号/会话 ID 添加。' : (p.note || (p.failed.length ? ('部分接口不可用：' + p.failed[0]) : '该适配器暂时没有拉到目录；可以在上方切换平台或手动输入号码添加。'));
      listBox.innerHTML = '<div class="help-empty picker-empty"><strong>没有找到匹配项</strong><p>' + esc(emptyHint) + '</p></div>';
    } else {
      listBox.innerHTML = filtered.slice(0, 300).map((it) => {
        const wv = proPickerValueForItem(it, p.targetKind);
        const selKey = proPickerSelKey(it, p.targetKind);
        const already = existing.some((x) => proLooseSameValue(x, wv, p.targetKind));
        const sel = p.sel.has(selKey);
        const isGroup = it.kind === 'group';
        const platTxt = proPlatShort(it.platform);
        const platCls = normPlat(it.platform) === 'wechat' ? 'wechat' : normPlat(it.platform) === 'red' ? 'qq' : 'plain';
        const label = String(it.name || it.nick || it.id || '');
        const initial = (label.trim()[0] || '?').toUpperCase();
        return '<label class="picker-item' + (sel ? ' sel' : '') + (already ? ' already' : '') + '" data-pick-sel="' + esc(selKey) + '">' +
          '<input type="checkbox" data-picker-check="' + esc(selKey) + '"' + (sel ? ' checked' : '') + (already ? ' disabled' : '') + '>' +
          '<span class="picker-avatar plat-' + platCls + '" aria-hidden="true">' + esc(initial) + '</span>' +
          '<div class="picker-item-copy"><div class="p-t-title">' + esc(label) + (it.nick && it.nick !== it.name ? '（' + esc(it.nick) + '）' : '') + '</div>' +
          '<div class="p-t-sub">' + esc(platTxt + ' · ' + (isGroup ? '群 ' : '私聊 ') + String(it.channel_id || it.id || '').replace(/@chatroom$/i, '')) + '</div></div>' +
          (already ? '<span class="picker-pill added">已添加</span>' : '<span class="picker-pill ' + platCls + '">' + esc(platTxt) + '</span>') + '</label>';
      }).join('') + (filtered.length > 300 ? '<div class="p-empty-inline">匹配较多，仅显示前 300 项；输入关键词或切换平台缩小范围</div>' : '');
    }
    if (cnt) cnt.textContent = '已选 ' + p.sel.size + ' 项';
    const okBtn = $('#picker-ok');
    if (okBtn) okBtn.textContent = p.sel.size ? ('添加所选 (' + p.sel.size + ')') : '添加所选';
    proRenderPickerSelected();
  }
  function proPickerManualAdd() {
    const p = PRO.picker;
    if (!p) return;
    const input = $('#picker-manual-id'), err = $('#picker-manual-error');
    const id = String(input ? input.value : p.manualId || '').trim();
    const showErr = (msg) => { if (err) { err.textContent = msg; err.hidden = false; } if (input) { input.setAttribute('aria-invalid', 'true'); input.focus({ preventScroll: true }); } };
    if (!id) { showErr('请输入群号或会话 ID'); return; }
    if (/\s/.test(id) || id.length > 200) { showErr('会话 ID 不能包含空格，且不超过 200 个字符'); return; }
    const plat = p.manualPlat === 'wechat' ? 'wechat' : 'red';
    const kind = p.manualKind === 'private' ? 'private' : 'group';
    const value = (p.targetKind === 'groups' || p.targetKind === 'users') ? id : plat + ':' + kind + ':' + id;
    const existing = proCurrentListForPicker(p);
    if (existing.some((x) => proLooseSameValue(x, value, p.targetKind)) || Array.from(p.sel.keys()).some((x) => proLooseSameValue(x, value, p.targetKind))) {
      showErr('这个会话已经在列表里，或已被勾选'); return;
    }
    const item = { id, channel_id: id, name: id, nick: '', platform: plat, kind: p.targetKind === 'users' ? 'private' : (p.targetKind === 'groups' ? 'group' : kind), target: plat + ':' + kind + ':' + id };
    p.sel.set(value, { value, item });
    p.manualId = ''; p.manualError = '';
    if (input) { input.value = ''; input.removeAttribute('aria-invalid'); }
    if (err) { err.hidden = true; err.textContent = ''; }
    proRenderPickerList();
    if (input) input.focus({ preventScroll: true });
    toast('已加入待添加列表');
  }
  async function proCommitPicker() {
    const p = PRO.picker;
    if (!p) return;
    const values = Array.from(p.sel.values()).map((entry) => entry.value).filter(Boolean);
    if (!values.length) { toast('先勾选或手动添加要加入的项'); return; }
    if (p.pickApply === 'settings-scope') {
      const kind = p.scopeKind || 'blacklist', feat = p.scopeFeature || '', side = p.scopeSide || '';
      const cur = scopeListOf(kind, feat, side);
      const merged = cur.slice();
      let added = 0;
      for (const v of values) {
        if (!merged.some((x) => proLooseSameValue(x, v, 'sessions'))) { merged.push(v); added += 1; }
      }
      proClosePicker();
      if (!added) { toast('所选会话已经在列表里了'); return; }
      settingsField(scopePathOf(kind, feat, side), merged.join('\n'));
      updateScopeEditorDom(kind, feat, side);
      toast('已加入 ' + added + ' 个会话，保存设置后生效');
      return;
    }
    if (p.pickApply === 'recall') {
      const cur = proCurrentListForPicker(p);
      const merged = cur.slice();
      let added = 0;
      for (const v of values) {
        if (!merged.some((x) => proLooseSameValue(x, v, 'targets'))) { merged.push(v); added += 1; }
      }
      proClosePicker();
      if (!added) { toast('所选目标已经在去处列表里了'); return; }
      setBusy(1);
      try {
        await proRecallSavePatch({ targets: merged, target: '' }, ['targets'], '');
        toast('已添加 ' + added + ' 个去处并立即生效');
      } catch (e) { toast('保存去处失败：' + (e.message || e), true); }
      finally { setBusy(-1); }
      return;
    }
    const draft = store.drafts[p.pkgId] && store.drafts[p.pkgId][p.feature];
    if (!draft) { proClosePicker(); return; }
    if (p.replaceScalarPath) {
      const sv = String(values[0] || '').trim();
      if (sv) proSetPath(draft, p.replaceScalarPath, sv);
      proClosePicker();
      proRerenderFieldWrapper(p.pkgId, p.feature, p.path);
      proRefreshChrome();
      return;
    }
    if (p.pickForKey) {
      const map = proGetPath(draft, p.path);
      const obj = (map && typeof map === 'object' && !Array.isArray(map)) ? map : {};
      let added = 0;
      for (const v of values) {
        const k = String(v).trim();
        if (k && !Object.prototype.hasOwnProperty.call(obj, k)) { obj[k] = {}; added += 1; }
      }
      proSetPath(draft, p.path, obj);
      proClosePicker();
      proRerenderFieldWrapper(p.pkgId, p.feature, p.path);
      toast(added ? ('已加入 ' + added + ' 个群覆盖，保存后生效') : '所选群已在覆盖列表里');
      return;
    }
    const arr = Array.isArray(proGetPath(draft, p.path)) ? proGetPath(draft, p.path).slice() : [];
    let added = 0;
    for (const v of values) {
      if (!arr.some((x) => proLooseSameValue(x, v, p.targetKind))) { arr.push(v); added += 1; }
    }
    proSetPath(draft, p.path, arr);
    proClosePicker();
    proRerenderFieldWrapper(p.pkgId, p.feature, p.path);
    toast(added ? ('已添加 ' + added + ' 项，点击保存后生效') : '这些项已经在列表里了');
  }
  function proRerenderFieldWrapper(pkgId, feature, path) {
    const wrapper = document.querySelector('#sheet-body .p-field[data-feature="' + CSS.escape(feature) + '"][data-path="' + CSS.escape(JSON.stringify(path)) + '"]');
    if (!wrapper) { renderSheetPreserve(); return; }
    const pkg = store.data.plugins.find((p) => p.id === pkgId);
    const schema = pkg.config_schema || [];
    let field;
    if (path.length === 1) field = schema.find((s) => s.key === path[0]);
    else {
      const top = schema.find((s) => s.key === path[0]) || { key: path[0], kind: 'table', default: {}, label: path[0] };
      field = proSubSchema(path.slice(0, -1), path[path.length - 1], proGetPath((store.drafts[pkgId] || {})[feature], path), top, feature);
    }
    if (!field) { renderSheetPreserve(); return; }
    const html = proRenderField(pkgId, feature, field, proGetPath((store.drafts[pkgId] || {})[feature], path), undefined, path);
    const tmp = document.createElement('div');
    tmp.innerHTML = html;
    const next = tmp.firstElementChild;
    wrapper.replaceWith(next);
    proRefreshChrome();
    if (PRO.cfgNav) proScheduleCfgNav(true);
    proScheduleTargetLabels();
  }

  /* ==================== UI Pro：迁移页与一键向导、历史栈与未保存守卫 ==================== */
  async function loadAmbient(silent = false) {
    if (!silent) setBusy(1);
    try {
      const res = await api('/api/plugins/ambient/panel/ambient_console');
      store.ambientData = (res && res.data !== undefined) ? res.data : res;
      store.ambientError = ''; store.dataRev += 1;
      if (store.tab === 'ambient') render(true);
    } catch (e) {
      store.ambientError = e.message || String(e);
      if (store.tab === 'ambient') render(true);
    } finally { if (!silent) setBusy(-1); }
  }
  function proMigWiz() {
    if (!PRO.migWiz) {
      PRO.migWiz = { candidates: null, scanning: false, from: '', targetRoot: '', planInfo: null, planning: false, confirmText: '', stopOld: false, applying: false, result: null, rollbackConfirm: '', rollingBack: false, rollbackResult: null, error: '' };
    }
    return PRO.migWiz;
  }
  const PRO_FEAT_CN = {
    anti_recall: '防撤回', ai_news: 'AI 资讯', ambient: '群聊搭话', autoreply: '自动回复', keyword_guard: '违禁词',
    live_remind: '开播提醒', lurker: '潜水清理', oai: 'AI 供应商', stats: '统计与回顾', webshot: '网页截图',
    welcome: '入群欢迎', gles: '纸单', song: '点歌', video_parse: '视频解析', echo: '回显', essence: '精华消息',
    gif: '动图', group_title: '群标题', image_split: '图片拆分', markdown: 'Markdown 渲染', media: '媒体',
    qqbot_forward: '合并转发', qr_scan: '二维码', recall: '消息撤回', repeater: '复读', sticker: '表情收藏',
    wordcloud: '词云', channel_info: '频道信息', help: '帮助', history: '历史消息', scheduler: '定时任务',
    console: '控制台', permission: '权限', migration: '迁移', stats_query: '统计查询', api_bridge: 'API 桥接',
  };
  function proFeatCn(raw) {
    const s = String(raw || '').trim();
    if (!s) return '';
    const base = s.replace(/^acumen[-_]?/i, '').replace(/[-_]\d+(\.\d+)*$/, '');
    return PRO_FEAT_CN[s] || PRO_FEAT_CN[base] || PRO_FEAT_CN[base.replace(/-/g, '_')] || PRO_FEAT_CN[s.split(/[\/:]/).pop()] || '';
  }
  function renderMigrate() {
    const m = store.migrateData || {};
    const v = store.migrateVerify;
    const w = proMigWiz();
    const recordCard = (label, present, rec) => '<div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">' + label + '</div><div class="hint">' + (present ? '本机已执行过迁移' : '没有迁移记录（全新安装时正常）') + '</div></div><span class="chip ' + (present ? 'ok' : 'outline') + '">' + (present ? esc(rec && rec.status || '已应用') : '无记录') + '</span></div>' +
      (present && rec ? '<div class="info-grid"><div class="info-tile"><b>计划编号</b><span>' + esc(rec.plan_id || '—') + '</span></div><div class="info-tile"><b>来源目录</b><span>' + esc(rec.from || '—') + '</span></div><div class="info-tile"><b>应用时间</b><span>' + esc(cnTime(rec.applied_at)) + '</span></div><div class="info-tile"><b>迁移前备份</b><span>' + esc(rec.pre_migration_dir || '—') + '</span></div></div>' : '') + '</div>';

    let verifyHtml = '<div class="empty-inline">点击「运行核验」检查迁移记录、数据文件与数据库完整性</div>';
    if (v) {
      const checks = v.checks || [];
      verifyHtml = '<div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">核验结果</div><div class="hint">' + esc(v.kind || '') + ' · ' + esc(v.plan_id || '') + '</div></div><span class="chip ' + (v.ok ? 'ok' : 'err') + '">' + (v.ok ? '通过' : '未通过') + '</span></div>' +
        (v.error ? '<div class="notice err">' + esc(v.error) + '</div>' : '') +
        (checks.length ? '<div class="check-list">' + checks.map((c) => '<div class="check-item"><span class="' + (c.ok ? 'ok' : 'bad') + '">' + (c.ok ? '✓' : '✗') + '</span><b>' + esc(c.name) + '</b><span>' + esc(c.detail || '') + '</span></div>').join('') + '</div>' : '') + '</div>';
    }

    /* 一键迁移向导 HTML */
    let candHtml = '';
    if (w.candidates !== null) {
      candHtml = w.candidates.length ? '<div class="kv-list" style="margin-top:10px">' + w.candidates.map((c) =>
        '<div class="kv-row" style="grid-template-columns:1fr;gap:6px"><div><b>' + esc(c.label || c.path) + '</b> <span class="hint-inline">' + esc(c.db_size_mb) + ' MB · ' + (c.running ? '正在运行' : '已停止') + '</span>' +
        '<div class="p-t-sub">' + esc(c.path) + '</div></div><div class="card-actions" style="margin:0">' +
        (c.is_current ? '<span class="chip outline">当前正在运行的实例</span>' : '<button type="button" class="tonal-btn primary" data-action="mig-choose" data-path="' + esc(c.path) + '" style="min-height:44px">选它并预检</button>') +
        '</div></div>').join('') + '</div>'
        : '<div class="p-empty-inline" style="margin-top:8px">默认位置没找到旧实例；可在下方手动填入旧实例目录。</div>';
    }
    const wizardScanCard = '<div class="card" style="margin-top:12px;border:1px solid color-mix(in srgb, var(--md-primary) 28%, transparent)">' +
      '<div class="switch-row" style="padding-top:0"><div><div class="label" style="font-size:1rem">一键迁移向导（自动识别旧实例）</div>' +
      '<div class="hint">把以前的旧机器人（旧单体版或上一代插件版）的配置、密钥、插件数据与历史消息搬到新目录，自动预检、迁移、核验和回退。</div></div>' +
      '<button type="button" class="tonal-btn" data-action="mig-scan" style="min-height:44px"' + (w.scanning ? ' disabled' : '') + '>' + (w.scanning ? '正在扫描…' : '扫描本机旧实例') + '</button></div>' +
      candHtml +
      '<div class="p-field" style="margin-top:10px"><div class="p-mini-lab">第 1 步：旧实例目录</div><div class="p-add-row"><input class="input" type="text" data-mig-from value="' + esc(w.from) + '" placeholder="例如 /data/data/com.termux/files/home/dev/acumen2" aria-label="旧实例目录"><button type="button" class="tonal-btn primary" data-action="mig-plan" style="min-height:44px"' + (w.planning ? ' disabled' : '') + '>' + (w.planning ? '预检中…' : '生成大白话预检') + '</button></div></div>' +
      '<div class="p-field"><div class="p-mini-lab">新实例放哪个新目录（可选，不与旧目录相同）</div><input class="input" type="text" data-mig-target value="' + esc(w.targetRoot) + '" placeholder="留空默认放在 ~/acumen-v3-new（建议预检前指定新空目录）" aria-label="新实例目标目录"></div>';

    let planHtml = '';
    if (w.planInfo) {
      const pl = w.planInfo.plan || {};
      const feats = Array.isArray(pl.features) ? pl.features : [];
      const migr = feats.filter((f) => (f.status || 'migrated') === 'migrated');
      const builtin = feats.filter((f) => f.status === 'builtin');
      const other = feats.filter((f) => !['migrated', 'builtin'].includes(f.status || 'migrated'));
      const ds = Array.isArray(pl.data_summary) ? pl.data_summary : [];
      const dbCounts = pl.db_counts || (pl.db && typeof pl.db === 'object' ? pl.db : null);
      const dbMsgs = dbCounts && (dbCounts.messages !== undefined ? dbCounts.messages : (dbCounts.rows !== undefined ? dbCounts.rows : null));
      const warns = [].concat(Array.isArray(pl.warnings) ? pl.warnings : []);
      const missPkgs = Array.isArray(pl.v2_packages_missing) ? pl.v2_packages_missing : [];
      const conflicts = w.planInfo.conflicts || pl.conflicts || [];
      const featName = (f) => { const raw = f.id || f.feature || f.name || f.package || ''; return proFeatCn(raw) || ('旧插件 ' + raw); };
      const bullets = [];
      bullets.push('读取旧配置并备份：账号连接、口令、指令前缀、黑白名单与功能开关全部保留（口令不显示明文）');
      if (migr.length || (!feats.length && pl.plugins)) bullets.push('迁移插件配置：' + (migr.length ? migr.length + ' 个插件功能（' + migr.slice(0, 8).map((f) => featName(f)).join('、') + (migr.length > 8 ? ' 等' : '') + '）' : '按原配置合并迁移'));
      if (builtin.length) bullets.push('已内置进宿主/控制台、无需再装的模块 ' + builtin.length + ' 个：' + builtin.slice(0, 8).map((f) => featName(f)).join('、') + (builtin.length > 8 ? ' 等' : ''));
      if (ds.length) bullets.push('复制插件数据 ' + ds.length + ' 份（' + ds.slice(0, 5).map((d) => (proFeatCn(d.name) || d.name || '数据') + ' ' + fmtSize(d.bytes || 0)).join('、') + (ds.length > 5 ? ' 等' : '') + '）');
      if (dbMsgs !== null && dbMsgs !== undefined) bullets.push('迁移历史消息数据库（约 ' + Number(dbMsgs).toLocaleString('zh-CN') + ' 条消息记录）');
      bullets.push('私聊推送目标会自动区分 QQ 与微信，避免把私聊内容误发到群聊');
      if (pl.space_available) bullets.push('磁盘空间检查：预计需要 ' + fmtSize(pl.space_required || 0) + '，当前可用 ' + fmtSize(pl.space_available));
      const flHtml = feats.length ? '<details class="sheet-more" style="margin-top:10px"><summary>查看逐项迁移明细（' + feats.length + ' 项）</summary><div class="kv-list" style="margin-top:8px;max-height:240px;overflow-y:auto">' +
        feats.slice(0, 60).map((f) => '<div class="kv-row"><div class="kv-key">' + esc(featName(f)) + '</div><div class="kv-val">' + (f.old_enabled !== undefined ? ('原' + (f.old_enabled ? '开启' : '停用') + ' · ') : '') + esc((f.notes && f.notes[0]) || (f.status === 'migrated' ? '自动映射到新配置' : f.status === 'builtin' ? '已内化为宿主/控制台能力' : f.status || '')) + '</div></div>').join('') + '</div></details>' : '';
      planHtml = '<div class="cfg-sec" id="mig-plan"><div class="p-sec-head"><div><h3>大白话预检结果</h3><div class="sub">来源：' + esc(w.planInfo.from) + '<br>目标新目录：' + esc(w.planInfo.target_root) + '</div></div></div>' +
        '<ul class="list-plain">' + bullets.map((b) => '<li style="font-size:.8125rem;line-height:1.5"><span aria-hidden="true" style="color:var(--md-primary);font-weight:800;margin-right:4px">✓</span>' + esc(b) + '</li>').join('') + '</ul>' + flHtml +
        (warns.length ? '<div class="p-inline-warn" style="color:var(--md-on-surface-variant)">⚠ 需要注意/缺失（' + warns.length + '）：' + warns.slice(0, 4).map((x) => esc(typeof x === 'string' ? x : (x.message || x.reason || '需核对'))).join('；') + '</div>' : '') +
        (missPkgs.length ? '<div class="hint-inline" style="margin-top:6px">⚠ 另有 ' + missPkgs.length + ' 个旧插件包本地尚未缓存，联网后可到「可获取 / 更新」一键补装。<details class="desc-more"><summary>查看缺失的插件</summary><p>' + esc(missPkgs.map((x) => proFeatCn(String(x)) || String(x)).join('、')) + '</p></details></div>' : '') +
        (other.length ? '<div class="p-inline-warn" style="color:var(--md-on-surface-variant)">⚠ 需人工确认的功能 ' + other.length + ' 个：' + other.slice(0, 6).map((f) => esc(featName(f))).join('、') + '</div>' : '') +
        (conflicts.length ? '<div class="p-inline-warn">冲突提醒（' + conflicts.length + '，处理后再迁移）：' + conflicts.slice(0, 5).map((x) => esc(typeof x === 'string' ? x : (x.reason || x.path || JSON.stringify(x)))).join('；') + '</div>' : '') +
        '<div class="hint-inline" style="margin-top:8px">为保护正在运行的机器人，网页向导把数据搬进一个<strong>新目录</strong>并做核验，不会原地覆盖当前运行实例。核验通过后按下方指引切换服务即可。</div>' +
        '<div class="p-field" style="margin-top:10px"><label class="switch-row" style="padding:6px 0"><span>迁移前自动停止旧实例进程</span><input type="checkbox" data-mig-stop-old' + (w.stopOld ? ' checked' : '') + ' style="width:22px;height:22px;accent-color:var(--md-primary)"></label></div>' +
        '<div class="p-field"><div class="p-mini-lab">输入「开始迁移」四个字确认执行</div><div class="p-add-row"><input class="input" type="text" data-mig-confirm value="' + esc(w.confirmText) + '" placeholder="开始迁移" autocomplete="off" aria-label="输入开始迁移确认">' +
        '<button type="button" class="tonal-btn primary" data-action="mig-apply" style="min-height:44px"' + (w.applying ? ' disabled' : '') + '>' + (w.applying ? '正在迁移并核验…' : '开始迁移并核验') + '</button></div></div></div>';
    }
    let resultHtml = '';
    if (w.result) {
      const r = w.result, ver = r.verify || {};
      const checks = ver.checks || [];
      const troot = (w.planInfo && w.planInfo.target_root) || w.targetRoot || '';
      const switchCmd = troot ? ('ACUMEN_HOME=' + troot + ' acumen restart\nACUMEN_HOME=' + troot + ' acumen console') : '';
      resultHtml = '<div class="card" style="margin-top:10px"><div class="switch-row" style="padding-top:0"><div><div class="label">一键迁移执行结果</div><div class="hint">' + (ver.ok ? '迁移完成，自动核验全部通过' : '迁移已写入，核验未全部通过（可在下方一键回滚）') + '</div></div><span class="chip ' + (ver.ok ? 'ok' : 'err') + '">' + (ver.ok ? '通过' : '未通过') + '</span></div>' +
        (checks.length ? '<div class="check-list" style="margin-top:8px">' + checks.map((c) => '<div class="check-item"><span class="' + (c.ok ? 'ok' : 'bad') + '">' + (c.ok ? '✓' : '✗') + '</span><b>' + esc(c.name) + '</b><span>' + esc(c.detail || '') + '</span></div>').join('') + '</div>' : '') +
        (switchCmd ? '<div class="sheet-section-title"><span>确认无误后切换新实例（复制到 Termux 执行）</span><button type="button" class="mini-btn" data-action="pro-copy" data-copy="' + esc(switchCmd) + '" style="min-height:44px">复制命令</button></div><pre class="code-block">' + esc(switchCmd) + '</pre>' : '') + '</div>';
    }

    const rollbackHtml = (w.planInfo || w.result) ? '<div class="card" style="margin-top:10px"><div class="label">一键回滚这次迁移</div><div class="hint" style="margin-bottom:8px">把新目录恢复到迁移前备份状态；不会动旧实例的原数据。输入「确认回滚」后执行。</div>' +
      '<div class="p-add-row"><input class="input" type="text" data-mig-rb-confirm value="' + esc(w.rollbackConfirm) + '" placeholder="确认回滚" aria-label="确认回滚文本"><button type="button" class="tonal-btn danger" data-action="mig-rollback" style="min-height:44px"' + (w.rollingBack ? ' disabled' : '') + '>' + (w.rollingBack ? '回滚中…' : '一键回滚') + '</button></div>' +
      (w.rollbackResult ? '<div class="hint-inline" style="margin-top:8px">回滚已完成：' + esc(w.rollbackResult.message || '已恢复迁移前状态') + '</div>' : '') + '</div>' : '';

    const wizardHtml = wizardScanCard + planHtml + resultHtml + rollbackHtml;

    const cmd = 'acumen migrate --from ~/旧实例目录 --dry-run\nacumen migrate --from ~/旧实例目录 --auto\nacumen migrate --verify\nacumen migrate --rollback';
    return '<div class="page"><header class="page-head"><div class="page-head-text"><h1 class="page-title" tabindex="-1">迁移与核验</h1><p class="page-sub">一键迁移旧实例到当前版本；也可查看历史迁移记录并运行只读核验。</p></div><div class="page-actions"><button type="button" class="mini-btn" data-action="migrate-refresh">读取状态</button><button type="button" class="mini-btn primary" data-action="migrate-verify">运行核验</button></div></header><div class="card">' +
      (store.migrateError ? '<div class="notice err">' + esc(store.migrateError) + '</div>' : '') + wizardHtml +
      '<p class="hint-inline" style="margin-top:14px">当前迁移记录状态：上一代记录 ' + (m.v2_present ? '有' : '无') + ' · 早期单体记录 ' + (m.v1_present ? '有' : '无') + '</p></div>' +
      '<div class="grid" style="margin-top:12px">' + recordCard('上一代插件版迁移', m.v2_present, m.v2) + recordCard('早期单体版迁移', m.v1_present, m.v1) + '</div>' +
      '<div class="section-head"><h2>核验</h2></div>' + verifyHtml +
      '<div class="section-head"><h2>命令行操作</h2><div class="section-actions"><button type="button" class="mini-btn" data-action="copy-id" data-copy-id="migrate-cmd">复制命令</button></div></div><div class="card"><pre class="code-block" id="migrate-cmd">' + esc(cmd) + '</pre><p class="hint-inline" style="margin:10px 0 0">推荐日常用「acumen migrate --from &lt;旧目录&gt; --auto」：自动预检、迁移、核验，核验失败自动回滚（需实例停止）。也可加 --dry-run 只看不搬。</p></div></div>';
  }

  /* ---------- 历史栈同步与弹层关闭守卫 ---------- */
  function proSyncUrl(extra = {}, push = false) {
    if (!history || !history.pushState) return;
    try {
      const u = new URL(location.href);
      u.searchParams.delete('t');
      const s = store.sheet;
      u.searchParams.delete('catalog');
      if (s && s.type === 'catalog') {
        u.searchParams.delete('view'); u.searchParams.delete('plugin'); u.searchParams.delete('panel');
        u.searchParams.set('catalog', s.id);
      } else if (s && s.type === 'help') {
        u.searchParams.delete('plugin'); u.searchParams.delete('panel');
        u.searchParams.set('view', 'help');
      } else if (s && s.type === 'plugin') {
        u.searchParams.delete('view'); u.searchParams.delete('panel');
        u.searchParams.set('plugin', s.id);
      } else if (s && s.type === 'panel') {
        u.searchParams.delete('view');
        u.searchParams.set('plugin', s.pkgId);
        u.searchParams.set('panel', s.panelId);
      } else {
        u.searchParams.delete('view'); u.searchParams.delete('plugin'); u.searchParams.delete('panel');
        const t = extra.tab || store.tab || 'home';
        if (t && t !== 'home') u.searchParams.set('tab', t); else u.searchParams.delete('tab');
      }
      const url = u.pathname + (u.search ? u.search : '') + u.hash;
      if (url === location.pathname + location.search + location.hash) push = false;
      const st = Object.assign({ acu: true }, extra);
      if (s) st.acuSheet = true;
      if (push) history.pushState(st, '', url); else history.replaceState(st, '', url);
    } catch {}
  }
  function proParseUrlState() {
    const p = new URLSearchParams(location.search);
    const tabRaw = p.get('tab');
    const tab = TAB_IDS.includes(tabRaw) ? tabRaw : 'home';
    const plugin = (p.get('plugin') || '').trim();
    const panel = (p.get('panel') || '').trim();
    const view = p.get('view');
    return { tab, plugin, panel, catalog: p.get('catalog'), help: view === 'help' };
  }
  async function proApplyUrlState(opts = {}) {
    const target = proParseUrlState();
    PRO.fromPop = true;
    try {
      if (target.catalog) { openCatalogDetail(target.catalog, true); } else if (target.help) {
        if (!store.sheet || store.sheet.type !== 'help') await openHelp({ fromPop: true });
      } else if (target.plugin && target.panel) {
        if (!store.sheet || store.sheet.type !== 'panel' || store.sheet.pkgId !== target.plugin || store.sheet.panelId !== target.panel) {
          openPanel(target.plugin, target.panel, { fromPop: true });
        }
      } else if (target.plugin) {
        if (!store.sheet || store.sheet.type !== 'plugin' || store.sheet.id !== target.plugin) {
          openPlugin(target.plugin, false, { fromPop: true });
        }
      } else {
        if (store.sheet) proCloseSheetNow(true);
        if (store.tab !== target.tab) await enterTab(target.tab, { fromPop: true });
      }
    } finally { PRO.fromPop = false; }
  }
  function proCloseSheetNow(skipHistory = false) {
    const sheet = $('#sheet'), scrim = $('#scrim');
    if (!sheet) return;
    sheet.classList.remove('open');
    scrim.classList.remove('show');
    sheet.classList.remove('sheet-wide');
    store.sheet = null;
    PRO.cfgNav = null;
    proCfgSyncBackTop(false);
    setTimeout(() => { if (!store.sheet) renderIfChanged(); }, 0);
    const bar = $('#sheet-savebar'); if (bar) bar.hidden = true;
    const back = store.focusReturn; store.focusReturn = null;
    setTimeout(() => { if (!sheet.classList.contains('open')) { sheet.hidden = true; scrim.hidden = true; } }, 320);
    if (back && typeof back.focus === 'function' && document.contains(back)) setTimeout(() => { try { back.focus({ preventScroll: true }); scrollTo(0, window.scrollY); } catch {} }, 0);
    if (!skipHistory) {
      if (history.state && history.state.acuSheet && history.length > 1) {
        PRO.expectPopClose = true;
        try { history.back(); } catch { proSyncUrl({}, false); }
      } else proSyncUrl({}, false);
    }
  }
  function proDiscardDraftsForPlugin(pkgId) {
    if (!pkgId || !store.data) return;
    const pkg = store.data.plugins.find((p) => p.id === pkgId);
    if (!pkg) return;
    for (const f of pkg.features || []) proDiscardDraftForFeature(pkg, f.id);
  }
  function hideSheet(forceOrEvent = false) {
    const force = forceOrEvent === true;
    if (!store.sheet) return;
    if (!force && !PRO.fromPop && proSheetDirty()) {
      const pkg = store.data && store.data.plugins.find((p) => p.id === store.sheet.id);
      let summaryHtml = '';
      if (pkg) {
        const info = proSheetDirtyKeys(pkg.id);
        const firstF = Object.keys(info.byFeature)[0];
        if (firstF) summaryHtml = proDiffSummaryHtml(pkg, firstF).html.slice(0, 20000);
      }
      confirmDialog({ title: '有未保存的修改', body: '当前设置改动还没有保存。可以保存后关闭，或放弃本次修改。', summaryHtml, confirmLabel: '放弃修改', cancelLabel: '继续编辑', extraLabel: '保存并关闭', danger: true }).then(async (choice) => {
        if (choice === 'extra') {
          setBusy(1);
          try {
            const fpkg = store.data && store.data.plugins.find((p) => p.id === store.sheet.id);
            if (fpkg) {
              const fids = Object.keys(proSheetDirtyKeys(fpkg.id).byFeature);
              if (fids.length) await proSaveFeatures(fpkg, fids);
            }
            if (!proSheetDirty()) proCloseSheetNow(false);
          } finally { setBusy(-1); }
          return;
        }
        if (choice) {
          if (store.sheet && store.sheet.type === 'plugin') proDiscardDraftsForPlugin(store.sheet.id);
          proCloseSheetNow(false);
        }
      });
      return;
    }
    proCloseSheetNow(false);
  }

  async function enterTab(tab, opts = {}) {
    if (!TAB_IDS.includes(tab)) return;
    const prevTab = store.tab;
    let closedSheet = false;
    if (store.sheet && !opts.keepSheet) {
      if (!opts.force && !PRO.fromPop && proSheetDirty()) {
        const ok = await confirmDialog({ title: '放弃未保存的设置修改？', body: '切换到其他页面前，当前插件有未保存的修改。', confirmLabel: '放弃并切换', cancelLabel: '留在当前页', danger: true });
        if (!ok) return;
        proDiscardDraftsForPlugin(store.sheet.id);
      }
      proCloseSheetNow(true);
      closedSheet = true;
    }
    if (!opts.force && tab !== prevTab && !store.sheet && typeof settingsDirty === 'function' && settingsDirty()) {
      const ok = await confirmDialog({ title: '放弃系统设置改动？', body: '系统设置页面有尚未保存的修改。', confirmLabel: '放弃并离开', cancelLabel: '继续编辑', danger: true });
      if (!ok) return;
      if (typeof buildSettingsForm === 'function') buildSettingsForm();
    }
    if (prevTab !== tab) {
      store.savedViews ||= {};
      store.savedViews[prevTab] = { query: store.query, sectionFilter: store.sectionFilter, quickFilter: store.quickFilter, top: window.scrollY };
      const saved = opts.fromPop && store.savedViews[tab];
      store.query = saved?.query || '';
      store.sectionFilter = saved?.sectionFilter || 'all';
      store.quickFilter = saved?.quickFilter || 'all';
      if (tab === 'ambient' || tab === 'oai') touchRecentPlugin(tab, { target: true });
    }
    const switching = prevTab !== tab;
    const seq = ++navSeq;
    const hadRendered = !!store.lastSig && !!store.lastTab && store.booted;
    if (switching) {
      const stack = store.tabStack || (store.tabStack = [prevTab]);
      if (opts.fromPop) {
        if (stack.length > 1 && stack[stack.length - 2] === tab) stack.pop();
        else if (stack[stack.length - 1] !== tab) stack.push(tab);
      } else {
        stack.push(tab);
        if (stack.length > 40) stack.shift();
      }
    }
    store.tab = tab;
    if (tab !== 'logs') { closeLogStream(); closeEventStream(); const jp = document.getElementById('log-jump-latest'); if (jp) { jp.hidden = true; jp.classList.remove('show'); } }
    else { store.eventsFollow = true; store.eventsUserPaused = false; store.eventsAway = 0; store.logFollow = true; store.logUserPaused = false; store.logsAway = 0; }
    const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    const tabDock = (t) => (({ available: 'installed', config: 'installed', oai: 'installed', ambient: 'installed', appearance: 'settings',
      updates: 'settings', recovery: 'settings', logs: 'settings', audit: 'settings', migrate: 'settings', backups: 'settings' })[t] || t);
    let navDir = opts.navDir || '';
    if (!navDir) {
      const a = MAIN_TABS.indexOf(tabDock(prevTab)), b = MAIN_TABS.indexOf(tabDock(tab));
      navDir = a >= 0 && b >= 0 && a !== b ? (b > a ? 'next' : 'prev') : (opts.fromPop ? 'prev' : 'next');
    }
    const targetScroll = switching ? (tab === 'logs' ? 0 : (opts.fromPop ? store.savedViews?.[tab]?.top || 0 : 0)) : window.scrollY;
    const bar = $('#topbar');
    if (switching && tab === 'recovery') { store.tasksExpanded = false; store.failedDismissedOpen = false; store.unverifiedOpen = false; }
    if (switching && bar) {
      bar.classList.add('no-scroll-anim');
      bar.toggleAttribute('data-scrolled', targetScroll > 10 || !!opts.section);
    }
    if (switching) {
      const cached = tabHasCachedData(tab);
      if (tab === 'jobs') store.jobsLimit = JOB_PAGE_SIZE;
      if (tab === 'recovery') { store.tasksExpanded = false; store.failedDismissedOpen = false; store.unverifiedOpen = false; }
      // 首次打开无缓存时先取数再一次性渲染；已有缓存时立刻渲染，动画结束后再静默刷新，避免过渡中途 DOM 跳动。
      if (!cached) {
        navPreload += 1;
        try { await preloadTabData(tab); }
        finally { navPreload -= 1; }
        if (seq !== navSeq) return;
      }
      render(true, { noEnter: true, navCommit: true, reuse: true });
      const stage = $('#content');
      const content = stage;
      let focused = false;
      if (opts.section) focused = scrollToSectionInstant(opts.section, true);
      if (!focused) {
        window.scrollTo(0, targetScroll);
        if (!opts.fromPop && content) {
          // 焦点迁移放到下一帧，避免点击事件里强制同步布局；画面仍在同一帧提交。
          requestAnimationFrame(() => {
            if (seq !== navSeq || store.tab !== tab) return;
            try { content.focus({ preventScroll: true }); } catch {}
          });
        }
      }
      if (bar) {
        bar.toggleAttribute('data-scrolled', focused ? window.scrollY > 10 : targetScroll > 10);
        requestAnimationFrame(() => requestAnimationFrame(() => bar.classList.remove('no-scroll-anim')));
      }
      if (!opts.fromPop) proSyncUrl({ tab }, !(opts.replaceHistory || closedSheet));
      if (hadRendered && !reduceMotion) animatePageEnter(stage);
      if (cached && tabHasLoader(tab)) {
        const skipRecovery = tab === 'recovery' && store.recoveryLoadedAt && Date.now() - store.recoveryLoadedAt < 15000;
        if (!skipRecovery) {
          setTimeout(() => {
            if (seq !== navSeq || store.tab !== tab || store.sheet) return;
            preloadTabData(tab).then(() => {
              if (seq !== navSeq || store.tab !== tab || store.sheet) return;
              render(false, { navCommit: true });
              ensureLogStream();
            }).catch(() => {});
          }, reduceMotion ? 0 : 220);
        }
      }
      ensureLogStream();
    } else {
      if (!hadRendered) {
        if (tab === 'recovery') { store.tasksExpanded = false; store.failedDismissedOpen = false; store.unverifiedOpen = false; }
        navPreload += 1;
        try { await preloadTabData(tab); }
        finally { navPreload -= 1; }
        if (seq !== navSeq) return;
      }
      render(true, { navCommit: true });
      if (bar) bar.classList.remove('no-scroll-anim');
      if (!opts.fromPop) proSyncUrl({ tab }, false);
      ensureLogStream();
    }
  }
  function proGoBackFromGesture(opts = {}) {
    const cur = store.tab;
    if (MAIN_TABS.includes(cur)) {
      const idx = MAIN_TABS.indexOf(cur);
      const prev = idx > 0 ? MAIN_TABS[idx - 1] : null;
      if (prev) { enterTab(prev, { navDir: 'prev' }).then(() => window.scrollTo(0, 0)).catch(() => {}); return true; }
      return false;
    }
    const prev = currentBackTab();
    if (!prev) return false;
    if (history.state && history.state.acu && history.length > 1) {
      const before = cur;
      PRO.gestureBack = { before, prev };
      try { history.back(); } catch {}
      setTimeout(() => {
        const pending = PRO.gestureBack;
        if (!pending || pending.before !== before) return;
        PRO.gestureBack = null;
        if (store.tab === before) enterTab(prev, { navDir: 'prev' }).then(() => window.scrollTo(0, 0)).catch(() => {});
      }, 280);
      return true;
    }
    enterTab(prev, { navDir: 'prev' }).then(() => window.scrollTo(0, 0)).catch(() => {});
    return true;
  }
  function proOnPopState(ev) {
    PRO.gestureBack = null;
    if (PRO.expectPopClose) {
      PRO.expectPopClose = false;
      // 关闭按钮已经关好弹层，这里只需确保背景页签与 URL 一致
      const st = proParseUrlState();
      if (!st.help && !st.plugin && store.tab !== st.tab) enterTab(st.tab, { fromPop: true });
      return;
    }
    if (store.sheet && proSheetDirty()) {
      // 先把 URL 推回当前弹层，避免后退键绕过未保存提示
      proSyncUrl({}, true);
      confirmDialog({ title: '放弃未保存的修改并返回？', body: '当前插件还有未保存的修改。', confirmLabel: '放弃并返回', cancelLabel: '继续编辑', danger: true }).then((ok) => {
        if (ok) {
          if (store.sheet && store.sheet.type === 'plugin') proDiscardDraftsForPlugin(store.sheet.id);
          proCloseSheetNow(true);
          proSyncUrl({}, false);
        }
      });
      return;
    }
    proApplyUrlState({ fromPop: true });
  }

  async function proWizardScan() {
    const w = proMigWiz();
    w.scanning = true; w.error = ''; render(true);
    try {
      const res = await api('/api/migrate/scan', { method: 'POST', body: {} });
      w.candidates = res.candidates || [];
    } catch (e) { w.error = e.message || String(e); toast('扫描失败：' + w.error, true); }
    finally { w.scanning = false; if (store.tab === 'migrate') render(true); }
  }
  async function proWizardPlan(fromPath) {
    const w = proMigWiz();
    const from = (fromPath || w.from || '').trim();
    if (!from) { toast('请先选择或填写旧实例目录', true); return; }
    w.from = from; w.planning = true; w.result = null; w.confirmText = ''; render(true);
    try {
      const body = { from };
      if (w.targetRoot.trim()) body.target_root = w.targetRoot.trim();
      const res = await api('/api/migrate/plan', { method: 'POST', body });
      w.planInfo = res;
      w.targetRoot = res.target_root || w.targetRoot;
      toast('预检完成，请核对下方清单');
    } catch (e) {
      w.planInfo = null;
      toast('预检失败：' + (e.message || e), true);
    } finally {
      w.planning = false;
      if (store.tab === 'migrate') {
        render(true);
        if (w.planInfo) setTimeout(() => {
          const el = document.getElementById('mig-plan');
          if (el) el.scrollIntoView({ block: 'start', behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
        }, 90);
      }
    }
  }
  async function proWizardApply() {
    const w = proMigWiz();
    if (!w.planInfo || !w.planInfo.plan_id) { toast('请先生成预检', true); return; }
    if (w.confirmText.trim() !== '开始迁移') { toast('请在输入框输入「开始迁移」四个字确认', true); const i = document.querySelector('[data-mig-confirm]'); if (i) i.focus(); return; }
    w.applying = true; w.result = null; render(true);
    try {
      const res = await api('/api/migrate/apply', {
        method: 'POST',
        body: { target_root: w.planInfo.target_root, plan_id: w.planInfo.plan_id, confirm: '开始迁移', stop_old: !!w.stopOld },
      });
      w.result = res;
      toast(res.verify && res.verify.ok ? '迁移完成且核验通过' : '迁移完成，但部分核验未通过，请查看结果', !(res.verify && res.verify.ok));
    } catch (e) {
      toast('迁移未执行：' + (e.message || e), true);
    } finally { w.applying = false; if (store.tab === 'migrate') render(true); }
  }
  async function proWizardRollback() {
    const w = proMigWiz();
    if (w.rollbackConfirm.trim() !== '确认回滚') { toast('请先在输入框输入「确认回滚」', true); return; }
    const troot = (w.planInfo && w.planInfo.target_root) || w.targetRoot;
    if (!troot) { toast('缺少要回滚的新目录路径', true); return; }
    w.rollingBack = true; render(true);
    try {
      const res = await api('/api/migrate/rollback', { method: 'POST', body: { target_root: troot, confirm: '确认回滚' } });
      w.rollbackResult = { message: (res.rollback && (res.rollback.status || res.rollback.message)) || '已回滚到迁移前状态' };
      w.result = null;
      toast('已回滚到迁移前状态');
    } catch (e) { toast('回滚失败：' + (e.message || e), true); }
    finally { w.rollingBack = false; if (store.tab === 'migrate') render(true); }
  }

  /* ==================== UI Pro：事件总线与启动初始化 ==================== */
  function proCtxFromWrapper(wrapper) {
    if (!store.sheet || store.sheet.type !== 'plugin' || !wrapper) return null;
    const pkgId = store.sheet.id, feature = wrapper.dataset.feature || (wrapper.dataset.path ? (JSON.parse(wrapper.dataset.path), null) : null) || wrapper.dataset.feature;
    const feat = wrapper.dataset.feature || (store.data.plugins.find((p) => p.id === pkgId)?.features?.[0]?.id);
    let path = null;
    try { path = JSON.parse(wrapper.dataset.path); } catch {}
    const draft = store.drafts[pkgId] && store.drafts[pkgId][feat];
    return { pkgId, feature: feat, path, draft, wrapper };
  }

  document.addEventListener('click', async (e) => {
    const tAct = e.target.closest && e.target.closest('[data-toast-act]');
    if (tAct) {
      e.preventDefault(); e.stopPropagation();
      const fn = PRO.toastAction;
      proToastDismiss();
      if (fn) { try { await fn(); } catch (err) { toast('撤销失败：' + (err.message || err), true); } }
      return;
    }
    const cmdHit = e.target.closest && e.target.closest('.cmd-top');
    if (cmdHit && !e.target.closest('button, a, input, select, textarea, summary')) {
      e.preventDefault();
      const cmdItem = cmdHit.closest('[data-cmd-copy]');
      if (cmdItem) proCopyText(cmdItem.dataset.cmdCopy || '');
      return;
    }
    const el = e.target.closest && e.target.closest('[data-action]');
    if (!el) return;
    const action = el.dataset.action;
    const BASE_OVERRIDE_ACTIONS = new Set(['save-config', 'reload-config', 'reset-config', 'panel-run', 'panel-run-with-params', 'panel-confirm', 'panel-cancel-confirm', 'remove-plugin']);
    const PRO_ACTIONS = new Set([
      'pro-copy', 'help-cat', 'help-clear-q', 'help-toggle-all', 'help-pick-plugin', 'help-reset-filters', 'sheet-jump',
      'go-ambient', 'go-oai', 'pro-sync-field', 'pro-enum-pick', 'pro-toggle-choice', 'pro-list-add', 'pro-list-del', 'pro-tpl-add', 'pro-tpl-del', 'pro-target-add',
      'pro-add-self-target', 'pro-time-add', 'pro-validate-targets', 'pro-field-reset', 'pro-eye', 'pro-insert-var',
      'pro-rule-add', 'pro-obj-add', 'pro-obj-del', 'pro-lr-target-add', 'pro-lr-st-add', 'pro-lr-st-del', 'pro-lr-pick-group',
      'pro-kv-add', 'pro-kv-del', 'pro-subkey-add', 'cfg-top', 'open-picker', 'picker-tab', 'picker-plat', 'picker-clear-search', 'picker-manual-plat', 'picker-manual-kind', 'picker-manual-add', 'picker-unselect', 'pro-discard-all', 'cfg-clear-search', 'cfg-dirty-only', 'cfg-jump', 'cfg-toggle-sections', 'gate-enable-panel',
      'mig-scan', 'mig-choose', 'mig-plan', 'mig-apply', 'mig-rollback',
      'recall-remove-target', 'recall-add-self-target', 'recall-add-manual-target', 'pro-validate-recall-dests',
    ]);
    if (!BASE_OVERRIDE_ACTIONS.has(action) && !PRO_ACTIONS.has(action)) return;
    e.preventDefault(); e.stopPropagation();
    try {
      if (action === 'cfg-clear-search') {
        const s = store.sheet; if (!s || s.type !== 'plugin') return;
        store.cfgQuery = ''; store.cfgDirtyOnly = false;
        const input = $('#sheet-body [data-cfg-search]'); if (input) input.value = '';
        proApplyConfigFilter(s.id);
        if (input) { try { input.focus({ preventScroll: true }); } catch {} }
        return;
      }
      if (action === 'cfg-dirty-only') {
        const s = store.sheet; if (!s || s.type !== 'plugin') return;
        store.cfgDirtyOnly = !store.cfgDirtyOnly;
        proApplyConfigFilter(s.id);
        return;
      }
      if (action === 'cfg-toggle-sections') {
        const body = $('#sheet-body'); if (!body) return;
        const rail = body.querySelector('.cfg-rail'); if (!rail) return;
        const open = !rail.classList.contains('open');
        rail.classList.toggle('open', open);
        el.setAttribute('aria-expanded', String(open));
        return;
      }
      if (action === 'cfg-top') { proCfgScrollTop(); return; }
      if (action === 'cfg-jump') { proCfgJump(el.dataset.target || ''); return; }
      if (action === 'pro-copy') { proCopyText(el.dataset.copy || '', el); return; }
      if (action === 'save-config') {
        if (!store.sheet || store.sheet.type !== 'plugin') return;
        const pkg = store.data.plugins.find((p) => p.id === store.sheet.id);
        if (!pkg) return;
        let fids = [el.dataset.feature].filter(Boolean);
        if (el.dataset.saveAllDirty === '1') {
          const info = proSheetDirtyKeys(pkg.id);
          fids = Object.keys(info.byFeature);
        }
        if (!fids.length) fids = (pkg.features || []).map((f) => f.id);
        await proSaveFeatures(pkg, fids, { force: true });
        return;
      }
      if (action === 'reload-config' || action === 'pro-discard-all') {
        const s = store.sheet, pkg = s && store.data.plugins.find((p) => p.id === s.id);
        if (!pkg) return;
        const info = proSheetDirtyKeys(pkg.id);
        if (!info.count) { toast('没有需要放弃的修改'); return; }
        const before = {
          drafts: proClone(store.drafts[pkg.id] || {}),
          base: proClone((store.draftBase && store.draftBase[pkg.id]) || {}),
          errors: Object.fromEntries(Object.entries(store.fieldErrors || {}).filter(([k]) => k.startsWith(pkg.id + ':'))),
        };
        const feature = el.dataset.feature;
        if (action === 'pro-discard-all' || el.dataset.saveAllDirty === '1') proDiscardDraftsForPlugin(pkg.id);
        else proDiscardDraftForFeature(pkg, feature);
        for (const k of Object.keys(store.fieldErrors || {})) if (k.startsWith(pkg.id + ':')) delete store.fieldErrors[k];
        renderSheetPreserve();
        toast('已放弃 ' + info.count + ' 项未保存的修改', false, {
          actionLabel: '撤销', duration: 8000,
          onAction: async () => {
            if (!store.data) return;
            if (!store.drafts[pkg.id]) store.drafts[pkg.id] = {};
            store.drafts[pkg.id] = proClone(before.drafts);
            if (!store.draftBase) store.draftBase = {};
            store.draftBase[pkg.id] = proClone(before.base);
            store.fieldErrors = Object.assign(store.fieldErrors || {}, before.errors);
            if (!store.sheet || store.sheet.type !== 'plugin' || store.sheet.id !== pkg.id) openPlugin(pkg.id);
            else renderSheetPreserve();
            toast('已恢复刚才放弃的修改');
          },
        });
        return;
      }
      if (action === 'reset-config') {
        const s = store.sheet, pkg = s && store.data.plugins.find((p) => p.id === s.id);
        const feature = el.dataset.feature;
        if (!pkg || !feature) return;
        const ok = await confirmDialog({ title: '恢复默认字段？', body: '把表单中的字段恢复为默认值（点保存后生效），未在表单建模的其他键保留。', confirmLabel: '恢复默认' });
        if (!ok) return;
        const schema = pkg.config_schema || [];
        const known = new Set(schema.map((f) => f.key));
        const prev = store.drafts[pkg.id][feature] || {};
        const next = {};
        for (const k of Object.keys(prev)) if (!known.has(k)) next[k] = proClone(prev[k]);
        for (const field of schema) {
          let def = field.default;
          if (def === undefined || def === null) def = field.kind === 'bool' ? false : field.kind === 'int' || field.kind === 'float' ? 0 : field.kind === 'list' ? [] : field.kind === 'table' ? {} : '';
          next[field.key] = proClone(def);
        }
        store.drafts[pkg.id][feature] = next;
        const prefix = pkg.id + ':' + feature + ':';
        for (const k of Object.keys(store.fieldErrors || {})) if (k.startsWith(prefix)) delete store.fieldErrors[k];
        renderSheetPreserve();
        toast('已载入默认字段，保存后生效');
        return;
      }
      if (action === 'panel-run') { await proTriggerPanelAction(el.dataset.panelAction); return; }
      if (action === 'panel-run-with-params') {
        const aid = el.dataset.panelAction;
        const params = {};
        document.querySelectorAll('#sheet-body [data-act-param][data-for-act="' + CSS.escape(aid) + '"]').forEach((inp) => { params[inp.dataset.actParam] = inp.value; });
        await proTriggerPanelAction(aid, params);
        return;
      }
      if (action === 'panel-cancel-confirm') {
        if (store.sheet && store.sheet.type === 'panel') { store.sheet.pendingAction = null; renderSheet(); }
        return;
      }
      if (action === 'panel-confirm') { await proTriggerPanelAction(el.dataset.panelAction); return; }
      if (action === 'remove-plugin') {
        const id = el.dataset.id;
        if (!(await confirmDialog({ title: '卸载插件？', body: '将移除插件代码并停用其全部功能；配置与数据默认保留，之后可从「可获取」重新安装。', confirmLabel: '卸载', danger: true }))) return;
        setBusy(1);
        try {
          await api('/api/plugins/' + encodeURIComponent(id) + '/remove', { method: 'POST', body: {} });
          hideSheet(true);
          proDiscardDraftsForPlugin(id);
          toast('已卸载，数据与配置已保留');
          await refresh(true);
        } finally { setBusy(-1); }
        return;
      }

      // ---- 以下都是本模块新增的 action ----
      if (action === 'help-cat') {
        store.helpCat = el.dataset.cat || 'all';
        document.querySelectorAll('.help-cat[data-action="help-cat"]').forEach((b) => {
          const on = (b.dataset.cat || 'all') === store.helpCat;
          b.classList.toggle('active', on); b.setAttribute('aria-pressed', String(on));
        });
        const j = document.querySelector('[data-help-jump]'); if (j && store.helpCat !== 'all') { store.helpPlugin = 'all'; j.value = 'all'; }
        proRenderHelpResultsDom();
        const bEl = $('#sheet-body'); if (bEl) bEl.scrollTop = 0;
        return;
      }
      if (action === 'help-clear-q') {
        store.helpQuery = '';
        const inp = $('#help-search-input'); if (inp) { inp.value = ''; inp.focus({ preventScroll: true }); }
        proRenderHelpResultsDom();
        return;
      }
      if (action === 'help-toggle-all') {
        store.helpAll = !store.helpAll;
        setBusy(1);
        try {
          store.help = await api('/api/help' + (store.helpAll ? '?all=1' : ''));
          renderSheet();
          const btn = document.querySelector('[data-action="help-toggle-all"]');
          if (btn) btn.focus({ preventScroll: true });
        } catch (err) { toast('读取帮助失败：' + (err.message || err), true); }
        finally { setBusy(-1); }
        return;
      }
      if (action === 'help-pick-plugin') {
        store.helpPlugin = el.dataset.pid || 'all';
        const j = document.querySelector('[data-help-jump]'); if (j) j.value = store.helpPlugin;
        proRenderHelpResultsDom();
        const bEl = $('#sheet-body'); if (bEl) bEl.scrollTop = 0;
        return;
      }
      if (action === 'help-reset-filters') {
        store.helpQuery = ''; store.helpCat = 'all'; store.helpPlugin = 'all';
        renderSheet();
        const inp = $('#help-search-input'); if (inp) inp.focus({ preventScroll: true });
        return;
      }
      if (action === 'sheet-jump') {
        const body = $('#sheet-body'), target = document.getElementById(el.dataset.target || '');
        if (body && target) {
          const top = target.getBoundingClientRect().top - body.getBoundingClientRect().top + body.scrollTop - 12;
          body.scrollTo({ top: Math.max(0, top), behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
        }
        document.querySelectorAll('.cfg-nav .cfg-nav-btn').forEach((b) => b.classList.toggle('active', b === el));
        return;
      }
      if (action === 'go-ambient') { proCloseSheetNow(true); await enterTab('ambient', { force: true, replaceHistory: true }); return; }
      if (action === 'go-oai') { proCloseSheetNow(true); await enterTab('oai', { force: true, replaceHistory: true }); return; }

      if (action === 'pro-sync-field') {
        await proSyncConfigField(store.sheet && store.sheet.id, el.dataset.feature || '', el.dataset.key || '', el);
        return;
      }

      const wrapper = el.closest('.p-field[data-path]');
      const ctx = wrapper ? proCtxFromWrapper(wrapper) : null;
      if (action === 'pro-enum-pick' && ctx) {
        proSetPath(ctx.draft, ctx.path, el.dataset.val);
        const val = el.dataset.val;
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        const nw = document.querySelector('#sheet-body .p-field[data-path="' + CSS.escape(JSON.stringify(ctx.path)) + '"] [data-val="' + CSS.escape(val) + '"]');
        if (nw) nw.focus({ preventScroll: true });
        return;
      }
      if (action === 'pro-toggle-choice' && ctx) {
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice().map(String) : [];
        const v = String(el.dataset.val || '');
        const next = arr.includes(v) ? arr.filter((x) => x !== v) : arr.concat([v]);
        proSetPath(ctx.draft, ctx.path, next);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        return;
      }
      if (action === 'pro-list-add' && ctx) {
        const inp = wrapper.querySelector('[data-add-input]');
        const raw = inp ? inp.value : '';
        const parts = raw.split(/[\s,，、;；]+/).map((x) => x.trim()).filter(Boolean);
        if (!parts.length) { if (inp) inp.focus(); return; }
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice() : [];
        const added = proListPushUniq(arr, parts);
        proSetPath(ctx.draft, ctx.path, arr);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        const nw = document.querySelector('#sheet-body .p-field[data-path="' + CSS.escape(JSON.stringify(ctx.path)) + '"] [data-add-input]');
        if (nw) nw.focus({ preventScroll: true });
        toast(added ? ('已添加 ' + added + ' 项') : '这些内容已经在列表里了');
        return;
      }
      if (action === 'pro-list-del' && ctx) {
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice() : [];
        const idx = Number(el.dataset.idx);
        if (idx >= 0 && idx < arr.length) arr.splice(idx, 1);
        proSetPath(ctx.draft, ctx.path, arr);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        return;
      }
      if (action === 'pro-tpl-add' && ctx) {
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice() : [];
        arr.push('');
        proSetPath(ctx.draft, ctx.path, arr);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        const areas = document.querySelectorAll('#sheet-body .p-field[data-path="' + CSS.escape(JSON.stringify(ctx.path)) + '"] [data-p-tpl]');
        if (areas.length) { const last = areas[areas.length - 1]; last.focus({ preventScroll: true }); last.scrollIntoView({ block: 'center' }); }
        return;
      }
      if (action === 'pro-tpl-del' && ctx) {
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice() : [];
        const idx = Number(el.dataset.idx);
        if (idx >= 0 && idx < arr.length) arr.splice(idx, 1);
        proSetPath(ctx.draft, ctx.path, arr);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        return;
      }
      if (action === 'pro-target-add' && ctx) {
        const inp = wrapper.querySelector('[data-add-input]');
        const raw = ((inp && inp.value) || '').trim();
        const tp = proParseTargetJs(raw, ctx.draft.platform || 'red');
        if (!tp || !tp.peer || /\s/.test(tp.peer)) { toast('目标格式不对：支持群号、private:QQ号 或 平台:private:ID', true); if (inp) inp.focus(); return; }
        const val = tp.norm + (tp.login ? ('|' + tp.login) : '');
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice() : [];
        if (!arr.some((x) => proLooseSameValue(x, val, 'targets'))) arr.push(val);
        proSetPath(ctx.draft, ctx.path, arr);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        const nw = document.querySelector('#sheet-body .p-field[data-path="' + CSS.escape(JSON.stringify(ctx.path)) + '"] [data-add-input]');
        if (nw) nw.focus({ preventScroll: true });
        return;
      }
      if (action === 'pro-add-self-target' && ctx) {
        const val = el.dataset.targetStr;
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice() : [];
        if (!arr.some((x) => proLooseSameValue(x, val, 'targets'))) arr.push(val);
        proSetPath(ctx.draft, ctx.path, arr);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        toast('已加入号主私聊去处，保存后生效');
        return;
      }
      if (action === 'pro-time-add' && ctx) {
        const inp = wrapper.querySelector('[data-time-add-input]');
        const val = proNormTimeInput(inp ? inp.value : '', el.dataset.keepSec === '1');
        if (!val) { toast('请选择有效时间', true); return; }
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice().map(String) : [];
        if (!arr.includes(val)) arr.push(val);
        arr.sort();
        proSetPath(ctx.draft, ctx.path, arr);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        return;
      }
      if (action === 'pro-validate-targets' && ctx) {
        const list = proGetPath(ctx.draft, ctx.path) || [];
        const pathCopy = ctx.path.slice(), pkgId = ctx.pkgId, feat = ctx.feature;
        await proValidateTargetsList(list, () => proRerenderFieldWrapper(pkgId, feat, pathCopy));
        return;
      }
      if (action === 'pro-field-reset' && ctx) {
        const topKey = el.dataset.key;
        if (ctx.path.length === 1) {
          const pkg = store.data.plugins.find((p) => p.id === ctx.pkgId);
          const sc = pkg && (pkg.config_schema || []).find((s) => s.key === topKey);
          let def = sc ? sc.default : '';
          if (def === undefined || def === null) def = sc && sc.kind === 'list' ? [] : sc && sc.kind === 'table' ? {} : '';
          const prevVal = proClone(ctx.draft[topKey]);
          ctx.draft[topKey] = proClone(def);
          const fk = ctx.pkgId + ':' + ctx.feature + ':' + topKey;
          if (store.fieldErrors) delete store.fieldErrors[fk];
          const pathCopy = [topKey], pkgId = ctx.pkgId, feat = ctx.feature;
          proRerenderFieldWrapper(pkgId, feat, pathCopy);
          proRefreshChrome();
          toast('已恢复「' + (sc ? proFieldLabel(sc) : topKey) + '」默认值（保存后生效）', false, {
            actionLabel: '撤销', duration: 6000,
            onAction: async () => {
              const d = (store.drafts[pkgId] || {})[feat];
              if (d) d[topKey] = proClone(prevVal);
              proRerenderFieldWrapper(pkgId, feat, pathCopy);
              proRefreshChrome();
            },
          });
        } else {
          const topSc = proFieldByKey(ctx.feature, path0(ctx.path)) || { default: {} };
          const defAt = proGetPath(topSc.default, ctx.path.slice(1));
          if (defAt === undefined) proDelPath(ctx.draft, ctx.path);
          else proSetPath(ctx.draft, ctx.path, proClone(defAt));
          proRerenderFieldWrapper(ctx.pkgId, ctx.feature, [ctx.path[0]]);
          proRefreshChrome();
          toast('已恢复该子项默认（保存后生效）');
        }
        return;
      }
      if (action === 'pro-eye') {
        const row = el.closest('.p-secret-row');
        const inp = row && row.querySelector('input');
        if (inp) { const show = inp.type === 'password'; inp.type = show ? 'text' : 'password'; el.textContent = show ? '藏' : '看'; inp.focus({ preventScroll: true }); }
        return;
      }
      if (action === 'pro-insert-var' && wrapper) {
        const inp = wrapper.querySelector('textarea.input:not([hidden])') || wrapper.querySelector('input.input[type="text"]');
        if (!inp) return;
        const tok = el.dataset.tok || '';
        const s = inp.selectionStart != null ? inp.selectionStart : inp.value.length;
        const t = inp.selectionEnd != null ? inp.selectionEnd : inp.value.length;
        inp.value = inp.value.slice(0, s) + tok + inp.value.slice(t);
        if (inp.dataset.pp || inp.dataset.pObjpath) proHandleSubInput(inp); else updateDraft(inp);
        try { inp.focus({ preventScroll: true }); inp.setSelectionRange(s + tok.length, s + tok.length); } catch {}
        return;
      }
      if (action === 'pro-rule-add' && ctx) {
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice() : [];
        arr.push({ match: '', action: ctx.draft.default_action || 'remind' });
        proSetPath(ctx.draft, ctx.path, arr);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        const cards = wrapper.parentElement ? document.querySelectorAll('#sheet-body .p-rule-card input.input') : [];
        if (cards.length) cards[cards.length - 1].focus({ preventScroll: true });
        return;
      }
      if (action === 'pro-obj-add' && ctx) {
        let sample = {};
        try { sample = JSON.parse(el.dataset.sample || '{}'); } catch {}
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice() : [];
        arr.push(proClone(sample));
        proSetPath(ctx.draft, ctx.path, arr);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        return;
      }
      if (action === 'pro-obj-del' && ctx) {
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice() : [];
        const idx = Number(el.dataset.idx);
        if (idx >= 0 && idx < arr.length) arr.splice(idx, 1);
        proSetPath(ctx.draft, ctx.path, arr);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        return;
      }
      if (action === 'pro-lr-target-add' && ctx) {
        const arr = Array.isArray(proGetPath(ctx.draft, ctx.path)) ? proGetPath(ctx.draft, ctx.path).slice() : [];
        arr.push({ group: '', streamers: [{ rid: '', name: '' }] });
        proSetPath(ctx.draft, ctx.path, arr);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        return;
      }
      if (action === 'pro-lr-st-add' && ctx) {
        const ti = Number(el.dataset.ti);
        const arr = proGetPath(ctx.draft, ctx.path);
        if (Array.isArray(arr) && arr[ti]) {
          if (!Array.isArray(arr[ti].streamers)) arr[ti].streamers = [];
          arr[ti].streamers.push({ rid: '', name: '' });
          proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
          proRefreshChrome();
        }
        return;
      }
      if (action === 'pro-lr-st-del' && ctx) {
        const ti = Number(el.dataset.ti), si = Number(el.dataset.si);
        const arr = proGetPath(ctx.draft, ctx.path);
        if (Array.isArray(arr) && arr[ti] && Array.isArray(arr[ti].streamers)) {
          arr[ti].streamers.splice(si, 1);
          proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
          proRefreshChrome();
        }
        return;
      }
      if (action === 'pro-lr-pick-group' && ctx) {
        const ti = Number(el.dataset.ti);
        proOpenPicker({ mode: 'groups', pkgId: ctx.pkgId, feature: ctx.feature, path: ctx.path, targetKind: 'groups', replaceScalarPath: ctx.path.concat([ti, 'group']) });
        return;
      }
      if (action === 'pro-kv-add' && ctx) {
        const inp = wrapper.querySelector('[data-kv-newkey]');
        const k = ((inp && inp.value) || '').trim();
        if (!k || /\s/.test(k)) { toast('请填写有效的群号', true); if (inp) inp.focus(); return; }
        const cur = proGetPath(ctx.draft, ctx.path);
        const obj = (cur && typeof cur === 'object' && !Array.isArray(cur)) ? proClone(cur) : {};
        if (Object.prototype.hasOwnProperty.call(obj, k)) { toast('这个群已经在覆盖列表里了'); return; }
        const isOverride = (ctx.feature === 'lurker' || ctx.feature === 'welcome') && ctx.path[ctx.path.length - 1] === 'groups';
        obj[k] = isOverride ? {} : (Object.values(obj).some((x) => typeof x === 'string') ? '' : {});
        proSetPath(ctx.draft, ctx.path, obj);
        proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
        proRefreshChrome();
        return;
      }
      if (action === 'pro-kv-del' && ctx) {
        const gk = el.dataset.gk;
        const cur = proGetPath(ctx.draft, ctx.path);
        if (cur && typeof cur === 'object' && !Array.isArray(cur)) {
          const obj = proClone(cur);
          delete obj[gk];
          proSetPath(ctx.draft, ctx.path, obj);
          proRerenderFieldWrapper(ctx.pkgId, ctx.feature, ctx.path);
          proRefreshChrome();
          toast('已移除该群的单独设置（保存后生效）');
        }
        return;
      }
      if (action === 'pro-subkey-add' && wrapper) {
        const inp = wrapper.querySelector('[data-subkey-name]');
        const k = ((inp && inp.value) || '').trim();
        const ppath = JSON.parse(wrapper.dataset.path);
        const feat = wrapper.dataset.feature, draft = store.drafts[store.sheet.id][feat];
        if (!k || /\s/.test(k)) { toast('请输入合法的子项名称（不含空格）', true); return; }
        const cur = proGetPath(draft, ppath);
        const obj = (cur && typeof cur === 'object' && !Array.isArray(cur)) ? proClone(cur) : {};
        if (Object.prototype.hasOwnProperty.call(obj, k)) { toast('已有同名子项'); return; }
        obj[k] = (feat === 'welcome' && ppath[0] === 'custom') ? [] : '';
        proSetPath(draft, ppath, obj);
        proRerenderFieldWrapper(store.sheet.id, feat, ppath);
        proRefreshChrome();
        return;
      }
      if (action === 'open-picker') {
        const pickApply = el.dataset.pickApply || '';
        const path = ctx ? ctx.path : null;
        proOpenPicker({
          mode: el.dataset.mode || 'targets', pkgId: ctx ? ctx.pkgId : 'anti_recall', feature: ctx ? ctx.feature : '',
          path, targetKind: el.dataset.targetKind || 'targets',
          pickForKey: el.dataset.pickForKey === '1', pickApply,
          scopeKind: el.dataset.scopeKind || '', scopeFeature: el.dataset.scopeFeature || '', scopeSide: el.dataset.scopeSide || '',
          manualFocus: el.dataset.manualFocus === '1',
        });
        return;
      }
      if (action === 'picker-tab') {
        if (PRO.picker) {
          const p = PRO.picker;
          p.tab = el.dataset.tab || 'groups';
          if (p.tab === 'groups') p.manualKind = 'group';
          else if (p.tab === 'friends') p.manualKind = 'private';
          proRenderPickerChrome(); proLoadPickerItems();
        }
        return;
      }
      if (action === 'picker-plat') {
        if (PRO.picker) {
          const p = PRO.picker;
          p.platform = el.dataset.plat || '';
          if (p.platform) p.manualPlat = p.platform;
          proRenderPickerChrome(); proLoadPickerItems();
        }
        return;
      }
      if (action === 'picker-manual-plat') {
        if (PRO.picker) {
          const p = PRO.picker;
          p.manualPlat = el.dataset.plat || 'red';
          p.platform = p.manualPlat;
          proRenderPickerChrome();
          proLoadPickerItems();
          setTimeout(() => { const i = $('#picker-manual-id'); if (i) i.focus({ preventScroll: true }); }, 60);
        }
        return;
      }
      if (action === 'picker-manual-kind') {
        if (PRO.picker) {
          const p = PRO.picker;
          p.manualKind = el.dataset.kind === 'private' ? 'private' : 'group';
          proRenderPickerChrome();
          setTimeout(() => { const i = $('#picker-manual-id'); if (i) i.focus({ preventScroll: true }); }, 40);
        }
        return;
      }
      if (action === 'picker-manual-add') {
        proPickerManualAdd();
        return;
      }
      if (action === 'picker-unselect') {
        if (PRO.picker) {
          PRO.picker.sel.delete(el.dataset.key || '');
          proRenderPickerList();
        }
        return;
      }
      if (action === 'picker-clear-search') {
        if (PRO.picker) {
          PRO.picker.query = '';
          const si = $('#picker-search-input'); if (si) { si.value = ''; si.focus({ preventScroll: true }); }
          proRenderPickerList();
        }
        return;
      }
      if (action === 'mig-scan') { await proWizardScan(); return; }
      if (action === 'mig-choose') { await proWizardPlan(el.dataset.path || ''); return; }
      if (action === 'mig-plan') { await proWizardPlan(); return; }
      if (action === 'mig-apply') { await proWizardApply(); return; }
      if (action === 'mig-rollback') { await proWizardRollback(); return; }

      if (action === 'recall-remove-target') {
        const pkg = store.data.plugins.find((p) => p.id === 'anti_recall');
        const cfg = (pkg && pkg.features[0] && pkg.features[0].config) || {};
        const arr = Array.isArray(cfg.targets) ? cfg.targets.map(String) : [];
        const idx = Number(el.dataset.idx);
        if (idx >= 0 && idx < arr.length) arr.splice(idx, 1);
        setBusy(1);
        try { await proRecallSavePatch({ targets: arr, target: '' }, ['targets'], '去处已更新并立即生效'); }
        catch (err) { toast('更新去处失败：' + (err.message || err), true); }
        finally { setBusy(-1); }
        return;
      }
      if (action === 'recall-add-self-target') {
        const pkg = store.data.plugins.find((p) => p.id === 'anti_recall');
        const cfg = (pkg && pkg.features[0] && pkg.features[0].config) || {};
        const arr = Array.isArray(cfg.targets) ? cfg.targets.map(String) : [];
        const v = el.dataset.targetStr;
        if (!arr.some((x) => proLooseSameValue(x, v, 'targets'))) arr.push(v);
        setBusy(1);
        try { await proRecallSavePatch({ targets: arr, target: '' }, ['targets'], '已保存去处，撤回内容将发到这里'); }
        catch (err) { toast('保存失败：' + (err.message || err), true); }
        finally { setBusy(-1); }
        return;
      }
      if (action === 'recall-add-manual-target') {
        const inp = document.querySelector('[data-recall-target-input]');
        const raw = ((inp && inp.value) || '').trim();
        const tp = proParseTargetJs(raw, 'red');
        if (!tp || !tp.peer) { toast('去处格式不对，支持群号 / private:QQ号 / 平台:private:ID', true); return; }
        const pkg = store.data.plugins.find((p) => p.id === 'anti_recall');
        const cfg = (pkg && pkg.features[0] && pkg.features[0].config) || {};
        const arr = Array.isArray(cfg.targets) ? cfg.targets.map(String) : [];
        const val = tp.norm;
        if (!arr.some((x) => proLooseSameValue(x, val, 'targets'))) arr.push(val);
        setBusy(1);
        try { await proRecallSavePatch({ targets: arr, target: '' }, ['targets'], '已添加去处并保存'); }
        catch (err) { toast('保存失败：' + (err.message || err), true); }
        finally { setBusy(-1); }
        return;
      }
      if (action === 'pro-validate-recall-dests') {
        const pkg = store.data.plugins.find((p) => p.id === 'anti_recall');
        const cfg = (pkg && pkg.features[0] && pkg.features[0].config) || {};
        let list = Array.isArray(cfg.targets) ? cfg.targets.slice() : [];
        if (!list.length && store.sheet && store.sheet.data && Array.isArray(store.sheet.data.destinations)) {
          list = store.sheet.data.destinations.map((x) => (x.platform || 'red') + ':' + (x.kind || 'private') + ':' + x.channel_id);
        }
        await proValidateTargetsList(list, null);
        return;
      }
    } catch (err) {
      toast(err.message || String(err), true);
    }
  }, true);
  function path0(p) { return Array.isArray(p) && p.length ? p[0] : ''; }

  // 输入与变更捕获处理
  let proPickerSearchTimer = null;
  document.addEventListener('input', (e) => {
    const t = e.target;
    if (!t || !t.dataset) return;
    if (t.hasAttribute('data-help-search')) {
      store.helpQuery = t.value;
      proRenderHelpResultsDom();
      e.stopPropagation();
      return;
    }
    if (t.hasAttribute('data-picker-search') && PRO.picker) {
      PRO.picker.query = t.value;
      clearTimeout(proPickerSearchTimer);
      proPickerSearchTimer = setTimeout(() => { if (PRO.picker) proRenderPickerList(); }, 40);
      e.stopPropagation();
      return;
    }
    if (t.hasAttribute('data-picker-manual-input') && PRO.picker) {
      PRO.picker.manualId = t.value;
      const err = $('#picker-manual-error'); if (err) { err.hidden = true; err.textContent = ''; }
      t.removeAttribute('aria-invalid');
      e.stopPropagation();
      return;
    }
    if (t.hasAttribute('data-p-tpl')) {
      if (store.sheet && store.sheet.type === 'plugin') {
        const pkgId = store.sheet.id, feature = t.dataset.feature || '', path = JSON.parse(t.dataset.pp || '[]'), idx = Number(t.dataset.idx);
        const draft = store.drafts[pkgId] && store.drafts[pkgId][feature];
        if (draft) {
          const arr = Array.isArray(proGetPath(draft, path)) ? proGetPath(draft, path).slice() : [];
          arr[idx] = t.value;
          proSetPath(draft, path, arr);
          const wrap = t.closest('.p-tpl-widget');
          if (wrap) {
            let vars = []; try { vars = JSON.parse(wrap.dataset.tplVars || '[]'); } catch {}
            const box = wrap.querySelector('[data-tpl-preview]');
            if (box && vars.length) box.textContent = proRenderTemplate((idx === 0 ? t.value : (arr[0] || '')) || '（输入文案后这里实时预览）', vars);
          }
          proRefreshChrome();
        }
      }
      e.stopPropagation();
      return;
    }
    if (t.hasAttribute('data-cmd-filter')) { proFilterPluginCommands(t); e.stopPropagation(); return; }
    if (t.hasAttribute('data-mig-from')) { proMigWiz().from = t.value; return; }
    if (t.hasAttribute('data-mig-target')) { proMigWiz().targetRoot = t.value; return; }
    if (t.hasAttribute('data-mig-confirm')) { proMigWiz().confirmText = t.value; return; }
    if (t.hasAttribute('data-mig-rb-confirm')) { proMigWiz().rollbackConfirm = t.value; return; }
    if (t.dataset.pkind === 'time' || t.hasAttribute('data-pp') || t.hasAttribute('data-p-objpath')) {
      proHandleSubInput(t);
      e.stopPropagation();
    }
  }, true);

  document.addEventListener('change', (e) => {
    const t = e.target;
    if (!t || !t.dataset) return;
    if (t.hasAttribute('data-help-jump')) {
      store.helpPlugin = t.value || 'all';
      proRenderHelpResultsDom();
      e.stopPropagation();
      return;
    }
    if (t.hasAttribute('data-picker-check') && PRO.picker) {
      const key = t.dataset.pickerCheck, p = PRO.picker;
      const it = p.items.find((x) => proPickerSelKey(x, p.targetKind) === key);
      if (t.checked && it) p.sel.set(key, { value: proPickerValueForItem(it, p.targetKind), item: it });
      else p.sel.delete(key);
      const row = t.closest('.picker-item'); if (row) row.classList.toggle('sel', t.checked);
      const cnt = $('#picker-count'); if (cnt) cnt.textContent = '已选 ' + p.sel.size + ' 项';
      const ok = $('#picker-ok'); if (ok) ok.textContent = p.sel.size ? ('添加所选 (' + p.sel.size + ')') : '添加所选';
      e.stopPropagation();
      return;
    }
    if (t.dataset.pRuleact !== undefined) {
      const idx = Number(t.dataset.pRuleact), base = JSON.parse(t.dataset.pathBase || '[]');
      const feat = (wrapperFeatureOf(t)) || 'keyword_guard';
      const s = store.sheet;
      if (s && s.type === 'plugin') {
        const draft = (store.drafts[s.id] || {})[feat];
        const arr = draft && proGetPath(draft, base.slice(0, -1));
        const item = Array.isArray(arr) ? arr[base[base.length - 1]] : null;
        if (item && typeof item === 'object') {
          item.action = t.value;
          if (t.value === 'mute' || t.value === 'recall_mute') { if (!item.minutes) item.minutes = Math.max(1, Math.round(Number(draft.mute_seconds || 600) / 60)); }
          else delete item.minutes;
        }
        const card = t.closest('.p-rule-card');
        const minBox = card && card.querySelector('[data-rule-min-box="' + idx + '"]');
        if (minBox) minBox.hidden = !(t.value === 'mute' || t.value === 'recall_mute');
        proRefreshChrome();
      }
      e.stopPropagation();
      return;
    }
    if (t.hasAttribute('data-welcome-text-mode')) {
      const s = store.sheet;
      const path = JSON.parse(t.dataset.welcomeTextMode || '[]');
      if (s && s.type === 'plugin') {
        const draft = (store.drafts[s.id] || {})[t.dataset.feature];
        const mode = t.value;
        if (mode === 'follow') proDelPath(draft, path);
        else if (mode === 'none') proSetPath(draft, path, '');
        else { const cur = proGetPath(draft, path); proSetPath(draft, path, (cur === undefined || cur === '') ? '欢迎 {name} ～' : cur); }
        const ed = document.querySelector('[data-welcome-text-editor="' + CSS.escape(t.dataset.welcomeTextMode) + '"]');
        if (ed) {
          ed.hidden = mode !== 'custom';
          const inp = ed.querySelector('input');
          if (inp && mode === 'custom') { inp.value = String(proGetPath(draft, path) || ''); }
        }
        proRefreshChrome();
      }
      e.stopPropagation();
      return;
    }
    if (t.hasAttribute('data-mig-stop-old')) { proMigWiz().stopOld = !!t.checked; return; }
    if (t.dataset.recallKey) {
      const k = t.dataset.recallKey, checked = t.checked;
      t.disabled = true;
      proRecallSavePatch({ [k]: checked }, null, '已保存并立即生效').then(() => {
        t.disabled = false;
      }).catch((err) => {
        t.disabled = false; t.checked = !checked;
        toast('保存失败：' + (err.message || err), true);
      });
      e.stopPropagation();
      return;
    }
    if (t.dataset.pkind === 'time' || t.hasAttribute('data-pp') || t.hasAttribute('data-p-objpath')) {
      proHandleSubInput(t);
      e.stopPropagation();
    }
  }, true);

  function wrapperFeatureOf(el) {
    const w = el.closest('[data-feature]');
    return w ? w.dataset.feature : '';
  }

  // 选择器底部固定按钮、下滑/焦点守卫与键盘快捷键
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && e.target && e.target.hasAttribute && e.target.hasAttribute('data-picker-manual-input')) {
      e.preventDefault(); proPickerManualAdd();
    }
  });
  $('#picker-close').addEventListener('click', proClosePicker);
  $('#picker-cancel').addEventListener('click', proClosePicker);
  $('#picker-scrim').addEventListener('click', proClosePicker);
  $('#picker-ok').addEventListener('click', () => { proCommitPicker(); });

  (function proBindToastPause() {
    const el = $('#toast');
    if (!el || el._proBound) return;
    el._proBound = true;
    el.addEventListener('pointerenter', () => {
      if (!el.classList.contains('show') || PRO.toastPaused) return;
      PRO.toastPaused = true;
      PRO.toastRemain = Math.max(0, PRO.toastEndAt - Date.now());
      clearTimeout(PRO.toastTimer);
    });
    el.addEventListener('pointerleave', () => {
      if (!PRO.toastPaused) return;
      PRO.toastPaused = false;
      if (el.classList.contains('show')) proToastSchedule(Math.max(1500, PRO.toastRemain));
    });
    el.addEventListener('focusin', () => el.dispatchEvent(new Event('pointerenter')));
    el.addEventListener('focusout', (ev) => { if (!el.contains(ev.relatedTarget)) el.dispatchEvent(new Event('pointerleave')); });
  })();

  document.addEventListener('toggle', (e) => {
    const t = e.target;
    if (!t || !t.classList) return;
    if (t.classList.contains('help-plugin') && t.dataset.hpId) {
      store.helpOpenIds[t.dataset.hpId] = !!t.open;
      return;
    }
    if (t.classList.contains('dismissed-history')) {
      const open = !!t.open;
      if (store.failedDismissedOpen !== open) { store.failedDismissedOpen = open; if (store.tab === 'recovery') render(true); }
    } else if (t.classList.contains('unverified-history')) {
      const open = !!t.open;
      if (store.unverifiedOpen !== open) { store.unverifiedOpen = open; if (store.tab === 'recovery') render(true); }
    }
  }, true);

  function proIsTyping(el) {
    if (!el || !el.tagName) return false;
    const tag = el.tagName.toUpperCase();
    return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || el.isContentEditable;
  }
  document.addEventListener('keydown', (e) => {
    // 选择器在最上层：处理 Escape 与焦点陷阱，阻止底层 sheet 抢走 Tab
    if (PRO.picker) {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); proClosePicker(); return; }
      if (e.key === 'Tab') {
        e.stopPropagation();
        const modal = $('#picker-modal');
        const f = Array.from(modal.querySelectorAll('button, input:not([type="hidden"]), select, [tabindex]:not([tabindex="-1"])')).filter((x) => !x.disabled && x.offsetParent !== null);
        if (!f.length) return;
        const first = f[0], last = f[f.length - 1], inside = modal.contains(document.activeElement);
        if (e.shiftKey && (!inside || document.activeElement === first)) { e.preventDefault(); last.focus(); }
        else if (!e.shiftKey && (!inside || document.activeElement === last)) { e.preventDefault(); first.focus(); }
        return;
      }
      if (e.key === 'Enter' && e.target && e.target.id === 'picker-search-input') {
        e.preventDefault();
        if (PRO.picker.sel.size) proCommitPicker();
        return;
      }
      return;
    }
    if (store.confirmResolver) return; // 交给宿主原有确认框键盘逻辑
    const sheetOpen = store.sheet && $('#sheet') && $('#sheet').classList.contains('open');
    if (sheetOpen && store.sheet.type === 'help') {
      if ((e.key === '/' && !proIsTyping(e.target)) || ((e.ctrlKey || e.metaKey) && String(e.key).toLowerCase() === 'k')) {
        e.preventDefault(); e.stopPropagation();
        const inp = $('#help-search-input');
        if (inp) { inp.focus({ preventScroll: true }); try { inp.select(); } catch {} }
        return;
      }
      if (e.target && e.target.hasAttribute && e.target.hasAttribute('data-help-search')) {
        if (e.key === 'Escape' && (e.target.value || '').length) {
          e.preventDefault(); e.stopPropagation();
          e.target.value = ''; store.helpQuery = ''; proRenderHelpResultsDom();
          return;
        }
        if (e.key === 'ArrowDown') {
          e.preventDefault(); e.stopPropagation();
          const first = Array.from(document.querySelectorAll('#help-results .help-cmd')).find((n) => !n.hidden);
          if (first) first.focus({ preventScroll: true });
          return;
        }
      }
      if (e.target && e.target.classList && e.target.classList.contains('help-cmd') && e.target.closest('#help-results')) {
        const vis = Array.from(document.querySelectorAll('#help-results .help-cmd')).filter((n) => !n.hidden);
        const idx = vis.indexOf(e.target);
        if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
          e.preventDefault(); e.stopPropagation();
          const next = e.key === 'ArrowDown' ? vis[Math.min(vis.length - 1, idx + 1)] : vis[Math.max(0, idx - 1)];
          if (next) next.focus({ preventScroll: true });
          return;
        }
        if (e.key === 'Enter') {
          const btn = e.target.querySelector('[data-action="pro-copy"]');
          if (btn) { e.preventDefault(); e.stopPropagation(); btn.click(); }
          return;
        }
        if (e.key === 'Escape') {
          e.preventDefault(); e.stopPropagation();
          const inp = $('#help-search-input'); if (inp) inp.focus({ preventScroll: true });
          return;
        }
      }
    }
    if (e.target && e.target.hasAttribute && e.target.hasAttribute('data-cmd-filter') && e.key === 'Escape' && e.target.value) {
      e.preventDefault(); e.stopPropagation();
      e.target.value = ''; proFilterPluginCommands(e.target);
    }
  }, true);

  window.addEventListener('popstate', proOnPopState);
  window.addEventListener('beforeunload', (e) => {
    if (proSheetDirty() || (typeof settingsDirty === 'function' && settingsDirty())) {
      e.preventDefault(); e.returnValue = '';
    }
  });
  // 初始历史记录规范化（去掉 URL 中可能残留的 t=，写入 state 供后退判断）
  try {
    if (!history.state || !history.state.acu) {
      const u = new URL(location.href); u.searchParams.delete('t');
      history.replaceState({ acu: true }, '', u.pathname + (u.search ? u.search : '') + u.hash);
    }
  } catch {}
  let logScrollTick = 0;
  window.addEventListener('scroll', () => {
    if (logScrollTick) return;
    logScrollTick = requestAnimationFrame(() => {
      logScrollTick = 0;
      if (store.tab !== 'logs') return;
      const events = store.logsMode === 'events';
      const mode = events ? 'events' : 'log';
      const newest = atLogNewest();
      const follow = events ? store.eventsFollow : store.logFollow;
      const paused = events ? store.eventsUserPaused : store.logUserPaused;
      if (newest) {
        if (!follow && !paused) setLogFollow(mode, true, {});
        if (events) store.eventsAway = 0; else store.logsAway = 0;
      } else if (follow && !paused) {
        setLogFollow(mode, false, {});
      }
      updateLogJumpPill();
    });
  }, { passive: true });

  /* ==================== UI Pro：SSE 实时日志合批渲染（低 DOM 抖动） ==================== */
  function openLogStream() {
    if (typeof EventSource === 'undefined' || store.logStream) return;
    const es = new EventSource('/api/logs/stream' + (token ? '?t=' + encodeURIComponent(token) : ''));
    store.logStream = es;
    es.addEventListener('ready', () => {
      store.logStreamOn = true;
      const el = $('#log-stream-state'); if (el) setText(el, 'SSE 实时推送中');
    });
    es.onmessage = (ev) => {
      try {
        const msg = JSON.parse(ev.data || '{}');
        const entries = msg.entries || [];
        if (!entries.length || !store.logsData) return;
        store.logsData.entries = (store.logsData.entries || []).concat(entries).slice(-4000);
        store.logsData.returned = store.logsData.entries.length;
        if (store.tab === 'logs' && !store.sheet && $('#log-entries')) proScheduleLogFlush();
      } catch {}
    };
    es.onerror = () => {
      store.logStreamOn = false;
      const el = $('#log-stream-state'); if (el) setText(el, '连接中断，重连中');
    };
  }
  function proScheduleLogFlush() {
    if (PRO.logFlushTimer) return;
    PRO.logFlushTimer = setTimeout(() => {
      PRO.logFlushTimer = null;
      if (store.tab === 'logs' && store.logsMode === 'system' && !store.sheet && $('#log-entries')) updateLogView();
    }, 700);
  }
  function updateLogView(opts = {}) {
    const box = $('#log-entries'); if (!box) return;
    const meta = $('#log-count');
    const rows = filteredLogs();
    const slice = rows.slice(-800).reverse();
    const total = rows.length;
    const fkey = logFilterKey();
    const prevKey = box.dataset.filterKey || '';
    const sameFilter = !opts.reset && prevKey === fkey && !!box.querySelector('.log-line, .log-empty');
    const prevTotal = Number(box.dataset.total || 0);
    const tailKey = logTailKey(rows);
    const prevTail = box.dataset.tailKey || '';
    const rowsChanged = !sameFilter || prevTail !== tailKey || prevTotal !== total;
    const topH = logTopBarOffset();
    const atNew = atLogNewest();
    let anchor = null;
    let canPrepend = false;
    let addedRows = [];
    if (!opts.reset && sameFilter && !atNew) {
      const lines = box.querySelectorAll('.log-line');
      for (let i = 0; i < lines.length; i++) {
        const r = lines[i].getBoundingClientRect();
        if (r.bottom > topH + 4) { anchor = { fromTop: i, top: r.top }; break; }
      }
    }
    if (sameFilter && !opts.reset && total > prevTotal && total - prevTotal <= 400 && box.querySelector('.log-line')) {
      addedRows = rows.slice(prevTotal);
      canPrepend = addedRows.length > 0 && addedRows.length === total - prevTotal;
    }
    const added = total - prevTotal;
    if (canPrepend) {
      box.insertAdjacentHTML('afterbegin', addedRows.slice().reverse().map(logRowHtml).join(''));
      const lines = box.querySelectorAll('.log-line');
      for (let i = lines.length - 1; i >= 800; i--) lines[i].remove();
      box.dataset.total = String(total);
      box.dataset.count = String(box.querySelectorAll('.log-line').length);
      box.dataset.tailKey = tailKey;
      if (anchor) {
        const target = box.querySelectorAll('.log-line')[anchor.fromTop + addedRows.length];
        if (target) window.scrollBy(0, target.getBoundingClientRect().top - anchor.top);
      }
      if (!atNew) store.logsAway = Number(store.logsAway || 0) + addedRows.length;
      if (opts.reset) store.logsAway = 0;
    } else if (rowsChanged) {
      box.innerHTML = slice.length ? slice.map(logRowHtml).join('') : '<div class="log-empty">没有匹配的日志</div>';
      box.dataset.filterKey = fkey;
      box.dataset.total = String(total);
      box.dataset.count = String(slice.length);
      box.dataset.tailKey = tailKey;
      if (opts.reset) store.logsAway = 0;
      else if (sameFilter && !atNew && added > 0) store.logsAway = Number(store.logsAway || 0) + added;
    } else if (box.dataset.count === undefined) {
      box.dataset.count = String(slice.length);
    }
    if (opts.toNewest) { setLogFollow('log', true, { user: true }); scrollLogToNewest(true); }
    if (meta) setText(meta, '最新在上 · 显示 ' + Math.min(800, rows.length) + ' / ' + rows.length + ' 条');
    updateLogJumpPill();
  }

  /* ==================== 6.4 底部导航：合成器胶囊 + 滚动安静收缩 + 跟手横滑 ==================== */
  let navPillTarget = '';
  const calmMotion = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  function navScale(nav) {
    const w = nav.getBoundingClientRect().width;
    return nav.offsetWidth ? w / nav.offsetWidth : 1;
  }
  function navMeasure(el) {
    const nav = $('.nav-dock');
    if (!nav || !el) return { x: 0, y: 0, w: 0, h: 0 };
    const nr = nav.getBoundingClientRect(), r = el.getBoundingClientRect();
    const scale = navScale(nav) || 1;
    return { x: (r.left - nr.left) / scale - nav.clientLeft, y: (r.top - nr.top) / scale - nav.clientTop, w: r.width / scale, h: r.height / scale };
  }
  function navPillBox(el) {
    const m = navMeasure(el);
    if (window.matchMedia('(min-width: 780px)').matches) return m;
    const w = Math.min(54, Math.max(40, m.w - 16));
    const h = Math.min(44, Math.max(36, m.h - 4));
    return { x: m.x + (m.w - w) / 2, y: m.y + (m.h - h) / 2, w, h };
  }
  function paintFree(x, y, w, h, stretch = 1) {
    const pill = $('#dock-indicator');
    if (!pill) return;
    const sx = Math.max(1, stretch), sy = 1 / Math.sqrt(sx);
    const cxp = x + w / 2, cyp = y + h / 2;
    pill.style.width = Math.max(0, w).toFixed(2) + 'px';
    pill.style.height = Math.max(0, h).toFixed(2) + 'px';
    pill.style.transform = 'translate3d(' + (cxp - w / 2).toFixed(2) + 'px,' + (cyp - h / 2).toFixed(2) + 'px,0) scale(' + sx.toFixed(3) + ',' + sy.toFixed(3) + ')';
  }
  function placePill(box) { paintFree(box.x, box.y, box.w, box.h, 1); }
  let navPillRaf = 0, navPillWantsAnim = false;
  function scheduleNavPill(animate = false) {
    const pill = $('#dock-indicator');
    if (!pill) return;
    if (!pill.dataset.painted) { paintNavPill(animate); return; }
    navPillWantsAnim = navPillWantsAnim || animate;
    if (navPillRaf) return;
    navPillRaf = requestAnimationFrame(() => {
      navPillRaf = 0;
      const wants = navPillWantsAnim; navPillWantsAnim = false;
      paintNavPill(wants);
    });
  }
  function paintNavPill(animate = false, force = false) {
    const nav = $('.nav-dock'), pill = $('#dock-indicator'), item = nav && nav.querySelector('.nav-item.active');
    if (!nav || !pill || !item) return;
    if (window.matchMedia('(min-width: 780px)').matches) return;
    const target = navPillBox(item);
    const first = !pill.dataset.painted;
    pill.dataset.painted = '1';
    const activeTab = item.dataset.tab || '';
    const changed = !!navPillTarget && navPillTarget !== activeTab;
    navPillTarget = activeTab;
    const moving = animate && !first && !calmMotion() && !nav.classList.contains('nav-dragging') && (changed || force);
    if (!moving) {
      nav.classList.add('pill-hold');
      placePill(target);
      void pill.offsetWidth;
      nav.classList.remove('pill-hold');
      return;
    }
    const from = navMeasure(pill);
    const dx = (target.x + target.w / 2) - (from.x + from.w / 2);
    const dur = Math.round(Math.min(320, Math.max(200, 200 + Math.abs(dx) * 0.42)));
    nav.style.setProperty('--zw-pill-dur', dur + 'ms');
    void pill.offsetWidth;
    placePill(target);
  }
  function syncNavPill() {
    const nav = $('.nav-dock'), pill = $('#dock-indicator');
    if (!nav || !pill || nav.classList.contains('nav-dragging')) return;
    paintNavPill(false);
  }
  (() => {
    const dock = $('.nav-dock'), peek = $('#dock-peek');
    if (!dock) return;
    const compact = () => window.matchMedia('(max-width: 779.98px)').matches;
    let drag = null, suppressClickUntil = 0;
    const items = () => Array.from(dock.querySelectorAll('.nav-item'));
    const activeId = () => { const a = dock.querySelector('.nav-item.active'); return a ? a.dataset.tab : ''; };
    const setCurrent = (id) => {
      for (const it of items()) {
        const on = it.dataset.tab === id;
        it.classList.toggle('active', on);
        if (on) it.setAttribute('aria-current', 'page'); else it.removeAttribute('aria-current');
      }
    };
    const setPeek = (id, x, cached = null) => {
      if (!peek) return;
      const item = items().find((it) => it.dataset.tab === id);
      if (!item) return;
      const label = item.querySelector('.nav-label');
      const b = peek.querySelector('b'), use = peek.querySelector('use'), icon = item.querySelector('use');
      if (b) b.textContent = (label && label.textContent) || '';
      if (use && icon) use.setAttribute('href', icon.getAttribute('href') || '#i-home');
      const pw = (cached && cached.pw) || peek.offsetWidth || 96;
      const px = Math.max(8, Math.min(window.innerWidth - pw - 8, x - pw / 2));
      peek.style.transform = 'translate3d(' + px.toFixed(1) + 'px,0,0)';
      const bottom = cached && cached.bottom !== undefined ? cached.bottom : (window.innerHeight - dock.getBoundingClientRect().top + 12);
      peek.style.bottom = bottom + 'px';
    };
    const measureDock = () => {
      const cs = getComputedStyle(dock);
      const scale = navScale(dock) || 1;
      const nr = dock.getBoundingClientRect();
      const padL = parseFloat(cs.paddingLeft) || 0, padR = parseFloat(cs.paddingRight) || 0, gap = parseFloat(cs.columnGap) || 0;
      const list = items();
      const content = dock.clientWidth - padL - padR;
      const cell = Math.max(1, (content - gap * (list.length - 1)) / list.length);
      const centers = list.map((_, i) => padL + cell / 2 + i * (cell + gap));
      const first = navMeasure(list[0]);
      return {
        scale, centers, cell, padBoxLeft: nr.left + dock.clientLeft * scale,
        itemTop: first.y, itemH: first.h, width: dock.clientWidth,
        pw: Math.min(54, Math.max(40, cell - 16)), ph: Math.min(44, Math.max(36, first.h - 4)),
        peekBottom: window.innerHeight - nr.top + 12, peekW: peek ? (peek.offsetWidth || 96) : 0,
      };
    };
    const paintFreeDrag = (xClient) => {
      if (!drag || !drag.m) return;
      const m = drag.m;
      const localX = Math.max(m.centers[0], Math.min(m.centers[m.centers.length - 1], (xClient - m.padBoxLeft) / m.scale));
      const nearest = m.centers.reduce((best, c, i) => Math.abs(c - localX) < Math.abs(m.centers[best] - localX) ? i : best, 0);
      const id = items()[nearest].dataset.tab;
      if (id !== drag.target) {
        drag.target = id; setCurrent(id); setPeek(id, xClient, { pw: m.peekW, bottom: m.peekBottom });
        if (navigator.vibrate) { try { navigator.vibrate(5); } catch {} }
      } else setPeek(id, xClient, { pw: m.peekW, bottom: m.peekBottom });
      const pill = $('#dock-indicator');
      if (!pill) return;
      const now = performance.now();
      const instant = drag.lastX === undefined ? 0 : (xClient - drag.lastX) / Math.max(1, now - drag.lastT);
      drag.velocity = (drag.velocity ?? 0) * 0.6 + instant * 0.4;
      drag.lastX = xClient; drag.lastT = now;
      const stretch = calmMotion() ? 1 : 1 + Math.min(0.08, Math.abs(drag.velocity) * 0.035);
      const sw = m.pw * stretch;
      const cx = Math.max(sw / 2, Math.min(m.width - sw / 2, localX));
      const cy = m.itemTop + m.itemH / 2;
      paintFree(cx - m.pw / 2, cy - m.ph / 2, m.pw, m.ph, stretch);
    };
    const cleanup = () => {
      if (drag && drag.timer) clearTimeout(drag.timer);
      window.removeEventListener('pointermove', move, true);
      window.removeEventListener('pointerup', up, true);
      window.removeEventListener('pointercancel', cancel, true);
      window.removeEventListener('blur', cancel);
      drag = null;
    };
    const activate = (x) => {
      if (!drag || drag.active || !compact()) return;
      drag.active = true;
      clearTimeout(drag.timer);
      drag.m = measureDock();
      dock.classList.add('nav-dragging');
      if (peek) peek.classList.add('show');
      paintFreeDrag(x);
      if (navigator.vibrate) { try { navigator.vibrate(8); } catch {} }
    };
    const move = (event) => {
      if (!drag || event.pointerId !== drag.id) return;
      const dx = event.clientX - drag.x0, dy = event.clientY - drag.y0;
      if (!drag.active) {
        if (Math.abs(dy) > 24 && Math.abs(dy) > Math.abs(dx) * 2) return cleanup();
        if (Math.abs(dx) < 8) return;
        activate(event.clientX);
      }
      if (!drag || !drag.active) return;
      if (event.cancelable) event.preventDefault();
      paintFreeDrag(event.clientX);
    };
    const goTab = (id, fromId) => {
      const from = fromId || activeId();
      const a = MAIN_TABS.indexOf(from), b = MAIN_TABS.indexOf(id);
      const navDir = a >= 0 && b >= 0 && a !== b ? (b > a ? 'next' : 'prev') : 'next';
      enterTab(id, { navDir }).then(() => window.scrollTo(0, 0)).catch(() => {});
    };
    const up = (event) => {
      if (!drag || event.pointerId !== drag.id) return;
      const state = drag; cleanup();
      if (peek) peek.classList.remove('show');
      if (!state.active) {
        if (state.pointerType !== 'mouse') {
          suppressClickUntil = performance.now() + 160;
          if (state.target && state.target !== state.original) goTab(state.target);
          else if (state.target === state.original) window.scrollTo({ top: 0, behavior: calmMotion() ? 'auto' : 'smooth' });
        }
        return;
      }
      suppressClickUntil = performance.now() + 200;
      dock.classList.remove('nav-dragging');
      const nr = dock.getBoundingClientRect();
      if (event.clientY < nr.top - 52 || event.clientY > nr.bottom + 52) {
        setCurrent(state.original); paintNavPill(true, true); return;
      }
      if (state.target && state.target !== state.original) {
        setCurrent(state.target);
        dock.dataset.activeTab = state.target;
        paintNavPill(true, true);
        goTab(state.target, state.original);
      } else paintNavPill(true, true);
    };
    const cancel = () => {
      if (!drag) return;
      const state = drag; cleanup();
      if (peek) peek.classList.remove('show');
      if (!state.active) return;
      dock.classList.remove('nav-dragging');
      setCurrent(state.original); paintNavPill(true, true);
    };
    dock.addEventListener('touchstart', (event) => { if (drag && compact() && event.cancelable) event.preventDefault(); }, { passive: false });
    dock.addEventListener('pointerdown', (event) => {
      if (!compact() || drag) return;
      if (event.pointerType === 'mouse' && event.button !== 0) return;
      const item = event.target.closest && event.target.closest('.nav-item');
      if (!item) return;
      drag = { id: event.pointerId, pointerType: event.pointerType, x0: event.clientX, y0: event.clientY, active: false, original: activeId(), target: item.dataset.tab, timer: 0 };
      if (event.pointerType !== 'mouse') event.preventDefault();
      drag.timer = setTimeout(() => activate(drag.x0), 180);
      window.addEventListener('pointermove', move, true);
      window.addEventListener('pointerup', up, true);
      window.addEventListener('pointercancel', cancel, true);
      window.addEventListener('blur', cancel);
    });
    dock.addEventListener('click', (event) => {
      if (performance.now() < suppressClickUntil) { event.preventDefault(); event.stopPropagation(); suppressClickUntil = 0; }
    }, true);
    dock.addEventListener('contextmenu', (event) => { if (drag) event.preventDefault(); });
    window.addEventListener('resize', () => { if (drag) cancel(); else { setMini(false); syncNavPill(); } });
    window.addEventListener('orientationchange', () => { if (drag) cancel(); else { setMini(false); syncNavPill(); } });
    if (document.fonts && document.fonts.ready) document.fonts.ready.then(() => { if (!drag) syncNavPill(); }).catch(() => {});
    /* 向下阅读时轻轻收起：整条 Dock 用合成器缩放，胶囊随容器一起缩放，不再单独重算坐标。 */
    let lastY = window.scrollY, ticking = false;
    const setMini = (mini) => {
      if (!compact()) mini = false;
      if (dock.hasAttribute('data-mini') === mini) return;
      dock.toggleAttribute('data-mini', mini);
    };
    window.addEventListener('scroll', () => {
      if (ticking) return;
      ticking = true;
      requestAnimationFrame(() => {
        ticking = false;
        const y = window.scrollY, delta = y - lastY;
        const bar = $('#topbar');
        if (bar) bar.toggleAttribute('data-scrolled', y > 10);
        if (!compact() || dock.classList.contains('nav-dragging') || dock.matches(':focus-within')) { lastY = y; if (!compact()) setMini(false); return; }
        if (y < 64) setMini(false);
        else if (delta > 12) setMini(true);
        else if (delta < -12) setMini(false);
        if (Math.abs(delta) > 12 || y < 64) lastY = y;
      });
    }, { passive: true });
    dock.addEventListener('focusin', () => setMini(false));
  })();

  /* ==================== 6.0 命令面板：搜索即行动（command palette） ==================== */
  let paletteIndexCache = null;
  function paletteOpen() { const el = $('#palette'); return !!el && !el.hidden; }
  function paletteBuildItems() {
    const d = store.data;
    if (paletteIndexCache && paletteIndexCache.data === d) return paletteIndexCache.items;
    const items = [];
    const add = (group, label, hint, icon, run, words = '', pri = 3) => items.push({ group, label, hint, icon, run, key: proNfkc(label).trim(), terms: proNfkc([label, hint, words].join(' ')), pri });
    const page = (label, hint, icon, to, part = '', words = '') => add('页面', label, hint, icon, () => enterTab(to, { navDir: 'next' }).then(() => { if (to === 'settings' && part) setSettingsTab(part, { scroll: true }); else window.scrollTo(0, 0); }), words, 1);
    page('首页', '总览、最近使用与实时动态', 'home', 'home', '', 'home 总览 动态');
    page('我的功能', '已安装功能、启用与配置', 'grid', 'installed', '', '插件 功能 安装');
    page('发现新功能', '从目录挑选并安装新功能', 'compass', 'available', '', '目录 安装 插件');
    page('搜索聊天记忆', '按关键词与成员检索聊天记录', 'history', 'memory', '', '记录 搜索 历史');
    page('实时日志', '消息与事件、系统日志', 'terminal', 'logs', '', '事件 调试 debug');
    page('后台任务', '查看排队、运行与失败任务', 'clock', 'jobs', '', '任务 队列');
    page('外观与主题', '基底色、强调色、字号与行距', 'palette', 'appearance', '', '主题 配色 暗色 亮色 字体 字号 行距 中性 基底');
    page('系统设置', '指令前缀、自动更新与系统工具', 'gear', 'settings', 'general', '设置 前缀 更新 工具');
    page('AI 供应商与房间', '连接模型、管理群聊 AI 房间', 'sparkle', 'oai', '', 'oai 模型 api 房间 对话 智能');
    page('角色与记录', '搭话人格、规则、手记与表情', 'chat', 'ambient', '', '人格 陪聊 角色 记录 表情');
    page('更新', '检查并安装页面、核心与功能更新', 'update', 'updates', '', '升级 版本');
    page('运行状态与消息送达', '连接、故障、回执与诊断', 'pulse', 'recovery', '', '失败 回执 诊断 健康');
    page('全部插件配置', '按功能集中调整所有配置项', 'plug', 'config', '', '配置 插件');
    page('审计记录', '查看配置、安装与设置操作历史', 'history', 'audit', '', '操作 日志 历史');
    page('迁移与核验', '从旧实例导入并核验数据', 'swap', 'migrate', '', '搬家 导入');
    page('配置备份', '手动备份、查看差异与一键恢复', 'archive', 'backups', '', '恢复 备份 回滚');
    add('页面', '帮助与指令', '搜索机器人指令与示例', 'book', () => openHelp({}), '指令 帮助 命令 help', 1);
    add('快捷操作', '切换深浅色', '在浅色与深色之间切换', 'moon', () => { toggleTheme(); }, '主题 暗色 亮色 夜间', 2);
    add('快捷操作', '刷新状态', '立即从宿主读取最新状态', 'refresh', () => { refreshNow(); }, '重载 更新 刷新', 2);
    add('快捷操作', '安装本地插件包', '选择 .apkg 文件离线安装', 'archive', () => { const input = $('#file-install'); if (input) input.click(); }, '离线 安装 本地 apkg', 2);
    [['日常', '名称、指令前缀与更新', 'general'], ['账号', '连接 QQ / 微信与 Satori 账号', 'connections'], ['范围', '全局黑白名单与功能生效范围', 'scopes'], ['维护', '路径、诊断与服务启停', 'system']].forEach(([label, hint, stab]) => {
      add('设置', label + '设置', hint, 'gear', () => enterTab('settings', { navDir: 'next' }).then(() => setSettingsTab(stab, { scroll: true })), '设置 ' + label + ' ' + hint, 2);
    });
    for (const pkg of (d && d.plugins) || []) {
      const name = workspace.title ? workspace.title(pkg) : (pkg.display_name || pkg.id);
      const hint = (pkg.tagline || pkg.summary || pkg.id || '').slice(0, 80);
      const icon = workspace.iconOf ? workspace.iconOf(pkg) : 'grid';
      const label = pkg.display_name && pkg.display_name !== name ? pkg.display_name : name;
      add('功能', label, hint, icon, () => { const b = document.createElement('button'); b.hidden = true; b.dataset.action = 'open-plugin'; b.dataset.id = pkg.id; document.body.appendChild(b); b.click(); b.remove(); }, [pkg.id, pkg.features && pkg.features.map((f) => f.id).join(' '), name].join(' '), 3);
      for (const cmd of pkg.commands || []) {
        add('指令', ((d.host && d.host.prefixes && d.host.prefixes[0]) || '/') + cmd.name, (cmd.note || label) + ' · ' + label, 'book', () => openHelp({ query: cmd.name }), [cmd.name, ...(cmd.aliases || []), label].join(' '), 4);
      }
    }
    // 最近使用优先出现在空查询建议里
    const recent = typeof recentPlugins === 'function' ? recentPlugins() : [];
    items.sort((a, b) => a.pri - b.pri);
    paletteIndexCache = { data: d, items, recent };
    return items;
  }
  let paletteItems = [], paletteActive = 0;
  function paletteRender(query = '') {
    const box = $('#palette-list'); if (!box) return;
    const all = paletteBuildItems().slice();
    const terms = proTerms(query);
    let list;
    if (!terms.length) {
      const recentIds = new Set(((paletteIndexCache && paletteIndexCache.recent) || []).map((r) => r.id));
      const recent = all.filter((x) => x.group === '功能' && [...recentIds].some((id) => x.terms.includes(proNfkc(id)))).slice(0, 3).map((x) => ({ ...x, group: '最近使用' }));
      const pages = all.filter((x) => x.group === '页面').slice(0, 9);
      list = [...recent, ...pages];
    } else {
      const groupRank = { '页面': 0, '设置': 1, '功能': 2, '指令': 3, '快捷操作': 4 };
      const scored = all.map((item) => {
        if (!terms.every((t) => item.terms.includes(t))) return null;
        let score = item.pri;
        if (item.key === terms.join(' ')) score -= 20;
        else if (terms.every((t) => item.key.includes(t))) score -= 6;
        if (item.key.startsWith(terms[0])) score -= 2;
        return { item, score };
      }).filter(Boolean);
      scored.sort((a, b) => ((groupRank[a.item.group] ?? 9) - (groupRank[b.item.group] ?? 9)) || (a.score - b.score) || a.item.label.localeCompare(b.item.label, 'zh'));
      list = scored.slice(0, 40).map((x) => x.item);
    }
    paletteItems = list;
    if (paletteActive >= list.length) paletteActive = 0;
    if (!list.length) {
      box.innerHTML = '<div class="palette-empty"><b>没有找到匹配项</b><span>换个关键词，或试试「设置」「记忆」「外观」</span></div>';
      const input = $('#palette-input'); if (input) input.setAttribute('aria-activedescendant', '');
      return;
    }
    const html = [];
    let lastGroup = '';
    list.forEach((item, i) => {
      if (item.group !== lastGroup) { html.push('<div class="palette-group" role="presentation">' + esc(item.group) + '</div>'); lastGroup = item.group; }
      html.push('<button type="button" role="option" id="pal-result-' + i + '" class="palette-item' + (i === paletteActive ? ' active' : '') + '" data-pidx="' + i + '" aria-selected="' + (i === paletteActive) + '">' +
        '<span class="palette-item-ico"><svg class="ico" aria-hidden="true"><use href="#i-' + esc(item.icon || 'grid') + '"/></svg></span>' +
        '<span class="palette-item-copy"><b>' + esc(item.label) + '</b><small>' + esc(item.hint) + '</small></span>' +
        '<span class="palette-item-enter">↵</span></button>');
    });
    box.innerHTML = html.join('');
    paletteSyncActive();
  }
  function paletteSyncActive() {
    const box = $('#palette-list'); if (!box) return;
    box.querySelectorAll('.palette-item').forEach((el) => {
      const on = Number(el.dataset.pidx) === paletteActive;
      el.classList.toggle('active', on); el.setAttribute('aria-selected', String(on));
      if (on) { el.scrollIntoView({ block: 'nearest' }); const input = $('#palette-input'); if (input) input.setAttribute('aria-activedescendant', el.id); }
    });
    if (!paletteItems.length) { const input = $('#palette-input'); if (input) input.setAttribute('aria-activedescendant', ''); }
  }
  function paletteMove(delta) {
    if (!paletteItems.length) return;
    paletteActive = (paletteActive + delta + paletteItems.length) % paletteItems.length;
    paletteSyncActive();
  }
  function openPalette(prefill = '') {
    const el = $('#palette'), scrim = $('#palette-scrim'), input = $('#palette-input');
    if (!el || !scrim) return;
    if (docIsBlockedByOtherModal()) return;
    el.hidden = false; scrim.hidden = false;
    store.paletteReturn = document.activeElement && document.activeElement.focus ? document.activeElement : null;
    paletteActive = 0;
    if (input) { input.value = prefill; }
    paletteRender(prefill);
    requestAnimationFrame(() => { el.classList.add('open'); scrim.classList.add('show'); });
    setShellInert(true);
    if (input) { input.focus({ preventScroll: true }); try { input.select(); } catch {} }
  }
  function docIsBlockedByOtherModal() {
    return !!(store.confirmResolver || store.sheet || (typeof PRO !== 'undefined' && PRO.picker) || !$('#photo-lightbox').hidden);
  }
  function closePalette(restore = true) {
    const el = $('#palette'), scrim = $('#palette-scrim');
    if (!el || el.hidden) return;
    el.classList.remove('open'); scrim.classList.remove('show');
    el.hidden = true; scrim.hidden = true;
    setShellInert(false);
    if (restore) { const target = store.paletteReturn; store.paletteReturn = null; if (target && document.contains(target) && target.focus) { try { target.focus({ preventScroll: true }); } catch {} } }
  }
  function paletteRun(idx) {
    const item = paletteItems[idx]; if (!item) return;
    closePalette(false);
    try { item.run(); } catch (err) { toast(err.message || String(err), true); }
  }
  (() => {
    const btn = $('#btn-palette'); if (btn) btn.addEventListener('click', () => openPalette());
    const scrim = $('#palette-scrim'); if (scrim) scrim.addEventListener('click', () => closePalette());
    const close = $('#palette-close'); if (close) close.addEventListener('click', () => closePalette());
    const input = $('#palette-input');
    if (input) {
      input.addEventListener('input', () => { paletteActive = 0; paletteRender(input.value); });
      input.addEventListener('keydown', (e) => {
        if (e.isComposing) return;
        if (e.key === 'ArrowDown') { e.preventDefault(); paletteMove(1); }
        else if (e.key === 'ArrowUp') { e.preventDefault(); paletteMove(-1); }
        else if (e.key === 'Home' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); paletteActive = 0; paletteSyncActive(); }
        else if (e.key === 'Enter') { e.preventDefault(); paletteRun(paletteActive); }
        else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closePalette(); }
        else if (e.key === 'Tab') {
          e.preventDefault();
          const focusables = [$('#palette-input'), ...document.querySelectorAll('#palette-list .palette-item'), $('#palette-close')].filter(Boolean);
          const pos = focusables.indexOf(document.activeElement);
          const next = focusables[(pos + (e.shiftKey ? -1 : 1) + focusables.length) % focusables.length];
          if (next) next.focus();
        }
      });
    }
    const list = $('#palette-list');
    if (list) {
      list.addEventListener('click', (e) => { const item = e.target.closest('.palette-item'); if (item) paletteRun(Number(item.dataset.pidx)); });
      list.addEventListener('mousemove', (e) => { const item = e.target.closest('.palette-item'); if (item && Number(item.dataset.pidx) !== paletteActive) { paletteActive = Number(item.dataset.pidx); paletteSyncActive(); } });
    }
    document.addEventListener('keydown', (e) => {
      if (e.isComposing) return;
      const mod = e.ctrlKey || e.metaKey;
      if (mod && e.key.toLowerCase() === 'k') {
        e.preventDefault(); e.stopPropagation();
        if (paletteOpen()) closePalette();
        else if (!docIsBlockedByOtherModal()) openPalette();
        return;
      }
      if (paletteOpen()) {
        if (e.key === 'Escape') { e.preventDefault(); closePalette(); }
        return;
      }
      if (e.key === '/' && !mod && !e.altKey && !(e.target && e.target.closest && e.target.closest('input,textarea,select,[contenteditable=true]')) && !docIsBlockedByOtherModal()) {
        // 保留首页/列表页的页内搜索习惯：直接聚焦页内搜索框；其余页面打开命令面板。
        const sr = $('.search-row');
        if (sr && !sr.hidden && $('#search')) return;
        e.preventDefault(); e.stopPropagation(); openPalette();
      }
    }, true);
  })();
  function paletteHandleUrlView(view) { /* reserved for deep links */ }

  /* ==================== 6.7 手势：页面与页内分页统一左右滑动 ==================== */
  (() => {
    const reduced = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    const content = $('#content');
    if (!content) return;
    const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
    let drag = null, suppressClickUntil = 0;
    const horizontalScrollable = (el) => !!el && el.scrollWidth > el.clientWidth + 4;
    const tabSkip = (t) => {
      if (!t || !t.closest) return true;
      if (t.closest('input,textarea,select,[contenteditable="true"],iframe,[data-noswipe],.sheet,.m3-dialog,.picker-modal,.photo-lightbox')) return true;
      const h = t.closest('pre,code,.json-pre,.cmd-tools,.log-view,.event-view');
      if (horizontalScrollable(h)) return true;
      return false;
    };
    const blockedOverlay = () => !!(store.confirmResolver || store.sheet || (typeof PRO !== 'undefined' && PRO.picker) || !$('#photo-lightbox').hidden || (typeof paletteOpen === 'function' && paletteOpen()));
    const SWIPE_SEQUENCE = ['home', 'installed', 'available', 'memory', 'jobs', 'settings'];
    const TAB_META = {
      home: { label: '首页', icon: '#i-home' },
      installed: { label: '已安装', icon: '#i-grid' },
      available: { label: '发现新功能', icon: '#i-compass' },
      memory: { label: '记忆', icon: '#i-history' },
      jobs: { label: '后台任务', icon: '#i-clock' },
      settings: { label: '设置', icon: '#i-gear' },
    };
    const SETTINGS_META = {
      general: { label: '日常', icon: '#i-gear' },
      connections: { label: '账号', icon: '#i-plug' },
      scopes: { label: '范围', icon: '#i-shield' },
      system: { label: '维护', icon: '#i-gear' },
    };
    const dragPeek = document.createElement('div');
    dragPeek.className = 'drag-peek'; dragPeek.setAttribute('aria-hidden', 'true');
    dragPeek.innerHTML = '<span class="drag-peek-ico"><svg class="ico" aria-hidden="true"><use href="#i-back"/></svg></span><span class="drag-peek-label"></span>';
    document.body.appendChild(dragPeek);
    const peekUse = dragPeek.querySelector('use'), peekLabel = dragPeek.querySelector('.drag-peek-label');
    const showPeek = (spec, side) => {
      if (!spec) { dragPeek.classList.remove('show'); return; }
      let labelText = spec.label || '';
      let iconHref = spec.icon || '#i-next';
      if (!labelText && spec.target && TAB_META[spec.target]) { labelText = TAB_META[spec.target].label; iconHref = TAB_META[spec.target].icon; }
      if (!labelText && spec.target) {
        const btn = document.querySelector('.nav-item[data-tab="' + spec.target + '"]');
        if (btn) {
          const label = btn.querySelector('.nav-label');
          const use = btn.querySelector('use');
          labelText = (label && label.textContent) || labelText;
          iconHref = (use && use.getAttribute('href')) || iconHref;
        }
      }
      if (peekLabel) peekLabel.textContent = labelText;
      if (peekUse) peekUse.setAttribute('href', iconHref);
      if (side === 'right') { dragPeek.style.left = 'auto'; dragPeek.style.right = '14px'; }
      else { dragPeek.style.right = 'auto'; dragPeek.style.left = '14px'; }
      dragPeek.classList.add('show');
    };
    // step = +1 表示向左滑（去右侧下一页），-1 表示向右滑（去左侧上一页）
    const swipeSpec = (step) => {
      const cur = store.tab;
      if (cur === 'settings') {
        const idx = Math.max(0, SETTINGS_TAB_IDS.indexOf(store.settingsTab || 'general'));
        const nextIdx = idx + step;
        if (nextIdx >= 0 && nextIdx < SETTINGS_TAB_IDS.length) {
          const tab = SETTINGS_TAB_IDS[nextIdx];
          const meta = SETTINGS_META[tab] || TAB_META.settings;
          return { kind: 'settings-tab', settingsTab: tab, target: 'settings', label: meta.label, icon: meta.icon };
        }
        const pi = SWIPE_SEQUENCE.indexOf('settings');
        const target = SWIPE_SEQUENCE[(pi + step + SWIPE_SEQUENCE.length) % SWIPE_SEQUENCE.length];
        return { kind: 'tab', target, label: TAB_META[target].label, icon: TAB_META[target].icon };
      }
      if (SWIPE_SEQUENCE.includes(cur)) {
        const idx = SWIPE_SEQUENCE.indexOf(cur);
        const target = SWIPE_SEQUENCE[(idx + step + SWIPE_SEQUENCE.length) % SWIPE_SEQUENCE.length];
        return { kind: 'tab', target, label: TAB_META[target].label, icon: TAB_META[target].icon };
      }
      if (step > 0) {
        const parent = pageParentTab(cur);
        const meta = TAB_META[parent] || { label: '返回', icon: '#i-next' };
        return { kind: 'tab', target: parent, label: meta.label, icon: meta.icon };
      }
      const back = currentBackTab();
      if (back) return { kind: 'back', target: back, label: '返回', icon: '#i-back' };
      return null;
    };
    const applySpec = (spec, direction) => {
      if (!spec) return;
      if (spec.kind === 'settings-tab') { setSettingsTab(spec.settingsTab, { direction }); return; }
      if (spec.kind === 'back') { proGoBackFromGesture(); return; }
      if (spec.target) enterTab(spec.target, { navDir: direction }).then(() => window.scrollTo(0, 0)).catch(() => {});
    };
    document.addEventListener('pointerdown', (e) => {
      if (drag) return;
      if (blockedOverlay()) return;
      if (e.target && e.target.closest && e.target.closest('.nav-dock, #dock-peek')) return;
      if (e.pointerType === 'mouse' && e.button !== 0) return;
      const inContent = !!(e.target && e.target.closest && e.target.closest('#content'));
      const homeSurface = store.tab === 'home' && !(e.target && e.target.closest && e.target.closest('.top-bar, .nav-dock, .sheet, .m3-dialog, .picker-modal, .photo-lightbox, .settings-tabs'));
      if (!inContent && !homeSurface) return;
      if (tabSkip(e.target)) return;
      drag = { id: e.pointerId, sx: e.clientX, sy: e.clientY, t: performance.now(), dx: 0, vx: 0, active: false, dir: 0, target: null, action: null };
    }, true);
    document.addEventListener('pointermove', (e) => {
      if (!drag || e.pointerId !== drag.id) return;
      const dx = e.clientX - drag.sx, dy = e.clientY - drag.sy;
      const dt = Math.max(1, performance.now() - drag.t);
      if (!drag.active) {
        if (Math.abs(dx) < 10 && Math.abs(dy) < 10) return;
        if (Math.abs(dy) > Math.abs(dx) * 1.15) { drag = null; return; }
        const spec = swipeSpec(dx < 0 ? 1 : -1);
        if (!spec) { drag = null; return; }
        drag.active = true;
        drag.dir = dx < 0 ? 1 : -1;
        drag.action = spec;
        drag.target = spec.target;
        document.body.classList.add('gesture-drag');
        const page = content.querySelector('.page'); if (page) page.classList.add('swiping');
        showPeek(spec, dx < 0 ? 'right' : 'left');
        if (navigator.vibrate) { try { navigator.vibrate(4); } catch {} }
      }
      if (e.cancelable) e.preventDefault();
      drag.dx = dx; drag.vx = dx / dt;
      const dir = dx < 0 ? 1 : -1;
      if (dir !== drag.dir) {
        const spec = swipeSpec(dir);
        if (spec) {
          drag.dir = dir; drag.action = spec; drag.target = spec.target;
          showPeek(spec, dx < 0 ? 'right' : 'left');
          if (navigator.vibrate) { try { navigator.vibrate(3); } catch {} }
        }
      }
      const page = content.querySelector('.page');
      if (page && !reduced()) {
        const cap = drag.action && drag.action.kind === 'back' ? 84 : 64;
        const shift = clamp(dx * 0.2, -cap, cap);
        page.style.transform = 'translate3d(' + shift.toFixed(1) + 'px,0,0)';
      }
    }, { passive: false });
    // Android Chromium 在横向跟手拖动时若 touchmove 默认行为未取消，会把 pointer 序列升级为 pointercancel；
    // 仅在已经识别为横向手势的拖动中阻止默认滚动，纵向滚动与普通点按不受影响。
    document.addEventListener('touchmove', (e) => {
      if (drag && drag.active) {
        if (e.cancelable) e.preventDefault();
      }
    }, { passive: false, capture: true });
    const settleTabBack = (page) => {
      if (!page) return;
      page.style.transition = reduced() ? 'none' : 'transform 220ms var(--md-sys-motion-spatial-default-easing)';
      page.style.transform = '';
      setTimeout(() => { page.style.transition = ''; page.classList.remove('swiping'); }, reduced() ? 0 : 240);
    };
    const finish = (e) => {
      if (!drag || e.pointerId !== drag.id) return;
      const d = drag; drag = null;
      const cancelled = e.type === 'pointercancel' || e.type === 'blur';
      document.body.classList.remove('gesture-drag');
      const page = content.querySelector('.page');
      dragPeek.classList.remove('show');
      if (!d.active || cancelled) { settleTabBack(page); return; }
      suppressClickUntil = Date.now() + 260;
      const threshold = Math.min(84, window.innerWidth * 0.18);
      const towardNext = d.dx < 0;
      const go = !!d.action && (Math.abs(d.dx) > threshold || (towardNext ? d.vx < -0.42 : d.vx > 0.42));
      if (page) { page.style.transition = 'none'; page.style.transform = ''; page.classList.remove('swiping'); }
      if (go) {
        suppressClickUntil = Date.now() + 340;
        applySpec(d.action, towardNext ? 'next' : 'prev');
      } else settleTabBack(page);
    };
    document.addEventListener('pointerup', finish);
    document.addEventListener('pointercancel', finish);
    window.addEventListener('blur', () => { if (drag) finish({ pointerId: drag.id, type: 'blur' }); });
    document.addEventListener('error', (e) => {
      const img = e.target;
      if (img && img.classList && img.classList.contains('account-avatar-img')) {
        img.hidden = true;
        const box = img.closest('.account-avatar'); if (box) box.classList.add('img-failed');
      }
    }, true);
    document.addEventListener('click', (e) => {
      if (Date.now() < suppressClickUntil) { e.preventDefault(); e.stopPropagation(); suppressClickUntil = 0; }
    }, true);
    document.addEventListener('keydown', (e) => {
      if (!e.altKey || e.ctrlKey || e.metaKey) return;
      if (blockedOverlay() || (e.target && e.target.closest && e.target.closest('input,textarea,select,[contenteditable=true]'))) return;
      if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
        e.preventDefault();
        const cur = store.tab;
        const step = e.key === 'ArrowRight' ? 1 : -1;
        if (SWIPE_SEQUENCE.includes(cur)) {
          applySpec(swipeSpec(step), step > 0 ? 'next' : 'prev');
        } else if (e.key === 'ArrowLeft') {
          proGoBackFromGesture();
        } else {
          const parent = pageParentTab(cur);
          if (parent !== cur) enterTab(parent, { navDir: 'next' }).then(() => window.scrollTo(0, 0)).catch(() => {});
        }
      }
    });
  })();

  /* ==================== 6.0 PWA 外壳缓存：静态资源瞬时复用，API 永远走网络 ==================== */
  if ('serviceWorker' in navigator && /^https?:$/.test(location.protocol)) {
    window.addEventListener('load', () => {
      const reg = () => navigator.serviceWorker.register('sw.js?v=10.0.0', { scope: './' }).catch(() => {});
      if (typeof requestIdleCallback === 'function') requestIdleCallback(reg, { timeout: 1800 }); else setTimeout(reg, 800);
    }, { once: true });
  }

})();
