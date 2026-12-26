// 首页、功能列表与搜索共用同一个操作模型。搜索只索引说明，不读取用户填写的值。
function createWorkspace({ store, esc, pluginSection, sectionLabel, pluginHasErrors, pluginAllDisabled,
  updateEntries, recentPlugins, installedForEntry, pluginListSort, proTerms, proNfkc, fmtUptime, fmtSize, platformName, fmtWhen, avatarSrc }) {
  const connLive = (c) => !!(c && (c.connected || c.events_live || c.online));
  const sectionIcon = { ai: 'sparkle', chat: 'chat', group: 'user', media: 'photo', feed: 'bell', system: 'grid' };
  const icons = {
    ambient: 'chat', oai: 'sparkle', welcome: 'user', sticker: 'face', help: 'book',
    ai_news: 'bell', song: 'note', repeater: 'swap', anti_recall: 'shield', keyword_guard: 'shield',
    stats: 'chart', video_parse: 'play', autoreply: 'chat', echo: 'terminal', recall: 'history',
    group_title: 'star', webshot: 'compass', live_remind: 'play', gles: 'archive', channel_info: 'plug',
  };
  const intents = {
    welcome: ['入群欢迎', '修改欢迎语、配图和入群验证', '新人 迎新 加群 进群 审批'],
    oai: ['AI 房间与模型', '连接模型，管理群聊里的 AI 房间', '供应商 API Key 密钥 人工智能 对话'],
    ambient: ['群聊搭话', '调整机器人主动接话的时机与频率', '人格 说话 陪聊 主动回复 聊天'],
    ai_news: ['AI 资讯', '订阅速报，安排日报和周报', '推送 定时 新闻'],
    autoreply: ['自动回复', '设置触发词和回复内容', '关键字 关键词 问答'],
    anti_recall: ['防撤回', '设置撤回提醒与消息保留时间', '撤销 找回'],
    keyword_guard: ['关键词防护', '管理违禁词和处理规则', '禁言 敏感词 屏蔽 过滤'],
    help: ['帮助', '设置群里的帮助指令', '命令'],
    sticker: ['表情包', '保存和查看群里的表情图片', '贴纸 斗图'],
  };
  const settings = [
    ['连接机器人', '添加账号、修改地址或口令', 'plug', 'settings', 'connections', '登录 离线 重连 掉线 satori QQ 微信'],
    ['名称与指令前缀', '修改机器人名称和指令开头', 'chat', 'settings', 'general', '改名 名字'],
    ['外观与阅读', '主题色、配色风格、字号与阅读配置', 'palette', 'appearance', '', '主题 夜间 暗色 亮色 字体 大小 配色 行色 行距 版心'],
    ['使用范围', '管理哪些群和成员可以使用', 'user', 'settings', 'scopes', '权限 黑名单 白名单 管理员'],
    ['更新', '检查机器人和功能的新版本', 'update', 'updates', '', '升级 自动更新'],
    ['消息送达与运行状态', '查看未送达的消息、连接和故障', 'pulse', 'recovery', '', '恢复 失败 发送 重启 诊断'],
    ['后台任务', '查看进度、取消或重试任务', 'clock', 'jobs', '', '排队'],
    ['记忆', '搜索聊天记录', 'history', 'memory', '', '历史 记录'],
    ['备份与还原', '找回之前的设置', 'archive', 'backups', '', '回退 恢复'],
    ['迁移旧实例', '从原目录导入数据', 'swap', 'migrate', '', '搬家'],
    ['日志与事件', '查看消息事件与系统运行记录', 'terminal', 'logs', '', '调试 日志 消息 群事件'],
    ['审计记录', '查看操作历史', 'history', 'audit', '', '操作记录'],
    ['高级设置', '连接端口、更新源与系统选项', 'gear', 'settings', 'system', '系统 仓库 地址'],
  ];
  function svg(id) {
    return '<svg class="ico" aria-hidden="true"><use href="#i-' + id + '"/></svg>';
  }
  const glyph = (icon, tone) => '<span class="task-icon tone-' + tone + '">' + svg(icon) + '</span>';
  const pluginGlyph = p => glyph(icons[p.id] || sectionIcon[pluginSection(p)] || 'grid', pluginSection(p));
  const jump = (to, part = '') => 'data-action="jump" data-to="' + to + '" data-part="' + part + '"';
  const detail = (id, field = '') => 'data-action="open-plugin" data-id="' + esc(id) + '" data-field="' + esc(field) + '"';
  const catalog = id => 'data-action="show-catalog-detail" data-id="' + esc(id) + '"';
  const title = p => intents[p.id]?.[0] || p.display_name || p.id;
  const sub = p => intents[p.id]?.[1] || p.tagline || p.summary || '';
  function row(attrs, icon, label, hint, end = '', cls = '') {
    return '<button type="button" class="task-row ' + cls + '" ' + attrs + '>' + icon +
      '<span class="task-copy"><b>' + esc(label) + '</b>' + (hint ? '<small>' + esc(hint) + '</small>' : '') +
      '</span>' + end + '<span class="task-next">' + svg('next') + '</span></button>';
  }
  function group(heading, content, more = '') {
    return '<section class="work-section"><div class="work-heading"><h2>' + esc(heading) + '</h2>' + more + '</div><div class="work-list">' + content + '</div></section>';
  }
  const link = (to, text) => '<button type="button" class="work-link" ' + jump(to) + '>' + esc(text) + svg('next') + '</button>';
  const stateBadge = (text, tone) => '<span class="state-' + tone + '">' + esc(text) + '</span>';
  function status(p, updating) {
    if (pluginHasErrors(p)) return stateBadge('需设置', 'error');
    if (pluginAllDisabled(p)) return stateBadge('已停用', 'off');
    if (updating) return stateBadge('可更新', 'update');
    if (p.pinned) return stateBadge('已锁版', 'off');
    return '';
  }
  function homeChoices(plugins) {
    const byId = new Map(plugins.map(p => [p.id, p]));
    const recent = recentPlugins().filter(x => byId.has(x.id));
    const presets = ['welcome', 'oai', 'ambient', 'autoreply', 'ai_news', 'anti_recall', 'sticker'];
    const choices = [];
    for (const item of [...recent, ...presets.map(id => ({id})), ...pluginListSort('installed', plugins)]) {
      const p = byId.get(item.id);
      if (!p || (!item.at && (pluginAllDisabled(p) || p.id === 'echo' || p.id === 'help'))) continue;
      byId.delete(item.id);
      const panel = item.panel && (p.panels || []).find(x => x.id === item.panel);
      let attrs = detail(p.id), name = title(p), hint = sub(p);
      if (panel) {
        attrs = 'data-action="open-panel" data-id="' + esc(p.id) + '" data-panel="' + esc(panel.id) + '"';
        name = panel.title || name;
        hint = title(p) + ' · 打开面板';
      } else if (item.target || (!item.at && p.id === 'oai')) {
        if (p.id === 'oai') { attrs = jump('oai'); name = 'AI 供应商与房间'; }
        else if (p.id === 'ambient') { attrs = jump('ambient'); name = '角色与记录'; hint = '管理聊天角色、手记和表情'; }
      }
      choices.push(row(attrs, pluginGlyph(p), name, hint, status(p), 'home-feature'));
      if (choices.length === 4) break;
    }
    return choices;
  }
  function heroArt() {
    return '<svg viewBox="0 0 240 220" fill="none" xmlns="http://www.w3.org/2000/svg" aria-hidden="true">' +
      '<circle cx="120" cy="110" r="88" stroke="currentColor" stroke-opacity=".12" stroke-width="1.2"/>' +
      '<circle cx="120" cy="110" r="66" stroke="currentColor" stroke-opacity=".16" stroke-width="1.2" stroke-dasharray="3 7"/>' +
      '<ellipse cx="120" cy="110" rx="112" ry="36" transform="rotate(-24 120 110)" stroke="currentColor" stroke-opacity=".1" stroke-width="1.2"/>' +
      '<circle cx="42" cy="62" r="3" fill="var(--zw-mascot-accent)" fill-opacity=".9"/>' +
      '<circle cx="205" cy="150" r="2.4" fill="currentColor" fill-opacity=".5"/>' +
      '<circle cx="192" cy="42" r="2" fill="currentColor" fill-opacity=".4"/>' +
      '<path d="M58 204c38-36 84-46 128-34v34H58Z" fill="currentColor" fill-opacity=".05"/>' +
      '<g transform="translate(120 112) rotate(-5)">' +
        '<path d="M-64 14C-64-24-34-46 4-46H8C48-46 70-25 70 10C70 40 48 58 27 63L24 77C22.7 82.7 18.1 83.4 13.5 80L-4 67C-46 67-64 44-64 14Z" fill="var(--zw-mascot-shadow, rgba(0,0,0,.18))" transform="translate(4 7)"/>' +
        '<path d="M-64 10C-64-28-34-48 4-48H8C48-48 70-27 70 8C70 37 48 55 27 60L24 74C22.7 79.7 18.1 80.4 13.5 77L-4 64C-46 64-64 41-64 10Z" fill="var(--zw-mascot-bg)"/>' +
        '<path d="M-52-18C-38-40-2-47 28-42" stroke="var(--zw-mascot-highlight, #fff)" stroke-width="4" stroke-linecap="round" stroke-opacity=".7"/>' +
        '<rect x="-38" y="-14" width="21" height="34" rx="10.5" fill="var(--zw-mascot-eye)"/>' +
        '<rect x="9" y="-14" width="21" height="34" rx="10.5" fill="var(--zw-mascot-eye)"/>' +
        '<circle cx="-29" cy="-5" r="4" fill="var(--zw-mascot-bg)" fill-opacity=".96"/><circle cx="18" cy="-5" r="4" fill="var(--zw-mascot-bg)" fill-opacity=".96"/>' +
        '<ellipse cx="-45" cy="20" rx="8" ry="4" fill="var(--zw-mascot-cheek)"/><ellipse cx="31" cy="20" rx="8" ry="4" fill="var(--zw-mascot-cheek)"/>' +
        '<path d="M-5-52C-1-72 14-88 38-88C47-88 50-82 43-75C30-63 13-56-5-52Z" fill="var(--zw-mascot-leaf, #47b99c)"/>' +
        '<path d="M-7-53C0-74 15-89 39-89C46-89 49-84 43-77C29-64 12-57-7-53Z" fill="var(--zw-mascot-accent)"/>' +
        '<path d="M-3-54C9-69 25-79 38-81C25-73 14-64 8-54Z" fill="var(--zw-mascot-highlight, #fff)" fill-opacity=".55"/>' +
      '</g></svg>';
  }
  function parseHomeLog(line) {
    const raw = String(line || '').trim();
    if (!raw) return null;
    let ts = 0, text = raw;
    const m = /^(\d{10})(?:\s*(\d{10}))?\s*(.*)$/.exec(raw);
    if (m) { ts = Number(m[2] || m[1]); text = m[3] || ''; }
    const level = /\b(ERROR|ERRO|error|failed|panic)\b/.test(text) ? 'error' : /\b(WARN|warn|timeout|retry)\b/.test(text) ? 'warn' : 'info';
    let at = '';
    if (ts) { try { at = new Date(ts * 1000).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false }); } catch {} }
    return { at, text: text || raw, level };
  }
  function renderHome() {
    const d = store.data;
    if (store.query.trim()) return renderResults();
    const conns = d.satori?.connections || [];
    const live = conns.filter(connLive).length;
    const accounts = d.host.satori_accounts;
    const unconfigured = !live && accounts === 0;
    const errors = d.plugins.filter(pluginHasErrors);
    const enabled = d.plugins.filter(p => !pluginAllDisabled(p)).length;
    const failed = Number(d.receipts_summary?.failed || 0);
    const pending = Number(d.receipts_summary?.unresolved || 0);
    const jobs = d.jobs?.counts || {};
    const active = Number(jobs.running || 0) + Number(jobs.queued || 0);
    const done = Number(jobs.done || 0);
    const updates = updateEntries().length;
    let tone = 'ok', kicker = '运行良好';
    let heading, hint, action, button;
    if (!live) {
      tone = 'warn'; kicker = accounts ? '暂时离线' : '等待连接';
      heading = unconfigured ? '连接你的机器人' : accounts ? '机器人暂时离线' : '连接机器人';
      hint = unconfigured ? '添加聊天账号，让知微在群里收发消息。' : '检查账号和连接地址，连上后就能收发消息。';
      action = jump('settings', 'connections');
      button = unconfigured ? '添加账号' : '连接设置';
    } else if (errors.length) {
      tone = 'err'; kicker = '需要处理';
      heading = errors.length + ' 项功能需要设置';
      hint = '先检查「' + title(errors[0]) + '」的配置。';
      action = detail(errors[0].id);
      button = '检查设置';
    } else if (!enabled) {
      tone = 'warn'; kicker = '等待启用';
      heading = '添加第一个功能';
      hint = '从欢迎新人到群聊互动，挑选你需要的功能。';
      action = jump(d.plugins.length ? 'installed' : 'available');
      button = '选择功能';
    } else {
      const hour = new Date().getHours();
      const salutation = hour < 5 ? '夜深了' : hour < 9 ? '早上好' : hour < 12 ? '上午好' : hour < 14 ? '中午好' : hour < 18 ? '下午好' : hour < 23 ? '晚上好' : '夜深了';
      heading = salutation + '，知微在岗';
      hint = live + ' 个账号在线 · ' + enabled + ' 项功能已启用 · 已稳定运行 ' + (fmtUptime ? fmtUptime(d.host.uptime_seconds) : '');
      action = jump('installed');
      button = '管理功能';
    }
    const now = new Date();
    const weekdays = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
    const dateLabel = (now.getMonth() + 1) + ' 月 ' + now.getDate() + ' 日 · ' + weekdays[now.getDay()];
    const metric = (value, label, note) => '<div class="hero-metric"><b>' + esc(String(value)) + '</b><span>' + esc(label) + '</span>' + (note ? '<small>' + esc(note) + '</small>' : '') + '</div>';
    const hintHtml = tone === 'ok' && live > 0
      ? '<span class="hero-fact">' + esc(live + ' 个账号在线') + '</span><span class="hero-fact">' + esc(enabled + ' 项功能已启用') + '</span><span class="hero-fact">已稳定运行 ' + esc(fmtUptime ? fmtUptime(d.host.uptime_seconds) : '') + '</span>'
      : esc(hint);
    const hero = '<section class="home-hero" aria-labelledby="home-hero-title">' +
      '<div class="hero-copy"><div class="hero-topline"><span class="hero-kicker" data-tone="' + tone + '">' + esc(kicker) + '</span><span class="hero-date">' + esc(dateLabel) + '</span></div>' +
        '<h1 class="hero-title" id="home-hero-title">' + esc(heading) + '</h1>' +
        '<p class="hero-sub">' + hintHtml + '</p>' +
        '<div class="hero-actions"><button class="lead-action" ' + action + '>' + esc(button) + svg('arrow') + '</button>' +
        '<button class="hero-ghost" ' + jump('logs') + '>' + svg('terminal') + '<span class="hero-ghost-long">查看日志</span><span class="hero-ghost-short">日志</span></button></div></div>' +
      '<div class="hero-art" aria-hidden="true">' + heroArt() + '</div>' +
      '<div class="hero-stats"><div class="hero-metrics">' +
        metric(live + '/' + Math.max(conns.length, accounts), '在线账号', live === conns.length && live > 0 ? '全部连接活跃' : '等待连接') +
        metric(enabled + '/' + d.plugins.length, '已启用功能', errors.length ? errors.length + ' 项待设置' : (updates ? updates + ' 项可更新' : '运行正常')) +
        metric(active ? active + ' 项' : done, active ? '正在处理' : '累计任务', active ? '后台进行中' : '已完成任务') +
      '</div></div></section>';
    const alerts = [];
    if (failed) alerts.push('<button type="button" class="home-alert" data-action="go-failed">' + glyph('chat', 'alert') + '<span class="task-copy"><b>' + failed + ' 条消息未送达</b><small>点这里查看原因、核对或忽略</small></span><span class="task-next">' + svg('next') + '</span></button>');
    if (pending) alerts.push('<button type="button" class="home-alert info" data-action="go-unresolved">' + glyph('clock', 'system') + '<span class="task-copy"><b>正在核对 ' + pending + ' 条消息</b><small>自动核对发送结果，无需你确认</small></span><span class="task-next">' + svg('next') + '</span></button>');
    const alertHtml = alerts.length ? '<div class="home-alerts">' + alerts.join('') + '</div>' : '';
    const quick = '<div class="home-quick" role="group" aria-label="快捷入口">' +
      '<button class="quick-tile" ' + jump('installed') + '><span class="task-icon tone-ai">' + svg('grid') + '</span><b>功能管理</b><small>' + d.plugins.length + ' 项功能</small></button>' +
      '<button class="quick-tile" ' + jump('memory') + '><span class="task-icon tone-media">' + svg('history') + '</span><b>搜索记忆</b><small>聊天记录全文</small></button>' +
      '<button class="quick-tile" ' + jump('logs') + '><span class="task-icon tone-group">' + svg('terminal') + '</span><b>实时日志</b><small>全部来源合流</small></button>' +
      '<button class="quick-tile" ' + jump('appearance') + '><span class="task-icon tone-feed">' + svg('palette') + '</span><b>外观与阅读</b><small>主题 · 字号</small></button></div>';
    const choices = homeChoices(d.plugins);
    const moreChoice = choices.length < 4 ? row(jump('available'), glyph('compass','ai'), '发现新功能', '从目录中选择适合你的功能') : '';
    const recentSection = '<section class="home-section home-recent" aria-labelledby="home-recent-title"><div class="home-section-head"><h2 id="home-recent-title">最近与常用</h2>' + link('installed', '全部功能') + '</div>' +
      '<div class="home-list">' + choices.join('') + moreChoice + '</div></section>';
    const accountRows = conns.length ? conns.map((c) => {
      const plat = platformName ? platformName(c.platform) : (c.platform || '平台');
      const platKey = /微信/.test(plat) || /wx|wechat/i.test(String(c.platform || '') + ' ' + String(c.adapter || '')) ? 'wechat' : (/QQ/i.test(plat) ? 'qq' : 'other');
      const on = connLive(c);
      const linking = !on && !!(c && c.online);
      const state = on ? '在线' : (linking ? '连接中' : '离线');
      const initial = plat === '微信' ? '微' : plat === 'QQ' ? 'Q' : (plat[0] || '?');
      const id = c.self_id || (String(c.login_id || '').split(':').slice(1).join(':') || c.login_id || '等待账号信息');
      const name = String(c.name || c.nick || '').trim();
      const title = name && name !== id ? plat + ' · ' + name : plat + ' · ' + id;
      const end = String(c.endpoint || '').replace(/^https?:\/\//, '').replace(/\/$/, '');
      const sub = [name && name !== id ? id : '', c.adapter || 'Satori', end].filter(Boolean).join(' · ');
      const src = avatarSrc && c.avatar ? avatarSrc(c) : '';
      const avatar = '<span class="account-avatar plat-' + platKey + '" aria-hidden="true"><span class="account-avatar-fallback">' + esc(initial) + '</span>' + (src ? '<img class="account-avatar-img" src="' + esc(src) + '" alt="" loading="lazy" decoding="async">' : '') + '</span>';
      return '<button type="button" class="account-row" ' + jump('settings', 'connections') + ' aria-label="' + esc(title + '，' + state + '，点按打开连接设置') + '">' + avatar +
        '<span class="account-copy"><b>' + esc(title) + '</b><small>' + esc(sub) + '</small></span>' +
        '<span class="account-state' + (on ? ' on' : linking ? ' linking' : '') + '"><i></i>' + state + '</span></button>';
    }).join('') : '<div class="account-row account-empty"><span class="account-avatar" aria-hidden="true"><span class="account-avatar-fallback">+</span></span><span class="account-copy"><b>还没有连接账号</b><small>添加 QQ 或微信的 Satori 连接后就能收发消息</small></span><span class="account-state"><i></i>未连接</span></div>';
    const accountSection = '<section class="home-section" aria-labelledby="home-accounts-title"><div class="home-section-head"><h2 id="home-accounts-title">机器人账号</h2>' + link('settings', '连接设置') + '</div><div class="accounts-card">' + accountRows + '</div></section>';
    const logLines = (d.logs || []).map(parseHomeLog).filter(Boolean).slice(-5).reverse();
    const logRows = logLines.length ? logLines.map((x) => '<div class="home-log-row" data-level="' + x.level + '"><time>' + esc(x.at || '—') + '</time><span>' + esc(x.text) + '</span></div>').join('') : '<div class="empty compact">还没有日志</div>';
    const logSection = '<section class="home-section" aria-labelledby="home-log-title"><div class="home-section-head"><h2 id="home-log-title">实时动态</h2>' + link('logs', '日志与事件') + '</div><div class="home-log-card" id="overview-log"><div class="home-log-list">' + logRows + '</div></div></section>';
    return '<div class="page home-page">' + hero + alertHtml + quick +
      '<div class="home-columns">' + recentSection + '<div class="home-side">' + accountSection + logSection + '</div></div></div>';
  }

  // 保留索引直到下一次宿主快照。对名称、设置项、指令分别排序，最多显示少量相关结果。
  let indexed = null, index = [];
  function indexEntries() {
    if (store.data === indexed) return index;
    indexed = store.data;
    index = [];
    const add = (priority, attrs, icon, name, hint, keywords = '') => {
      index.push({ priority, attrs, icon, name, hint, key: proNfkc(name), terms: proNfkc([name, hint, keywords].join(' ')) });
    };
    for (const [name,hint,icon,to,part,words] of settings) add(2,jump(to,part),glyph(icon,'system'),name,hint,words);
    for (const p of indexed.plugins) {
      const icon = pluginGlyph(p), name = title(p);
      add(1,detail(p.id),icon,name,sub(p),[p.id,p.display_name,intents[p.id]?.[2],sectionLabel(pluginSection(p)),...(p.keywords || [])].join(' '));
      for (const f of p.config_schema || []) {
        if (!f.label || f.key === 'enabled') continue;
        add(4,detail(p.id,f.key),icon,f.label, name + ' · 设置', f.key + ' ' + (f.section || ''));
      }
      for (const panel of p.panels || []) {
        if (!panel.title) continue;
        const attrs = ['ambient','oai'].includes(p.id) ? jump(p.id) :
          'data-action="open-panel" data-id="' + esc(p.id) + '" data-panel="' + esc(panel.id) + '"';
        add(3,attrs,icon,panel.title,name + ' · 面板');
      }
      for (const c of p.commands || []) {
        if (pluginAllDisabled(p)) continue;
        const cmd = (c.prefix === false ? '' : (indexed.host.prefixes || ['/'])[0] || '') + c.name;
        add(5,'data-action="find-command" data-command="' + esc(c.name) + '"',glyph('book','system'),cmd,name + ' · 查看指令用法',(c.aliases || []).join(' '));
      }
    }
    for (const e of indexed.catalog || []) if (!installedForEntry(e)) {
      add(2,catalog(e.id),pluginGlyph(e),title(e),'未安装 · ' + sub(e),[e.id,intents[e.id]?.[2],e.display_name].join(' '));
    }
    return index;
  }
  function renderResults() {
    const words = proTerms(store.query), query = words.join(' ');
    const score = r => r.priority + (r.key === query ? -20 : words.every(w => r.key.includes(w)) ? -6 : 0);
    const results = indexEntries().filter(r => words.every(w => r.terms.includes(w))).sort((a,b) => score(a)-score(b));
    const visible = results.slice(0,store.homeLimit || 10);
    const entries = visible.map(r => row(r.attrs,r.icon,r.name,r.hint)).join('');
    const empty = '<div class="empty"><strong>没有找到相关功能</strong>试试“欢迎语”“账号”或“指令前缀”</div>';
    const extra = visible.length < results.length ? '<button type="button" data-action="more-results" class="work-link">显示更多结果</button>' : '';
    return '<div class="page home-page work-results">' + group(results.length ? '找到 ' + results.length + ' 项' : '搜索结果', entries || empty,
      '<button class="work-link" data-action="clear-filters">清空搜索</button>') + extra + '</div>';
  }
  function tabs(installed) {
    const count = store.data.plugins.length;
    const tab = (to, label, active, icon) => '<button type="button" ' + jump(to) + ' aria-pressed="' + active + '">' + svg(icon) +
      '<span class="library-tab-label">' + label + '</span>' + (to === 'installed' ? '<span class="library-tab-count">' + count + '</span>' : '') + '</button>';
    return '<div class="library-tabs" role="group" aria-label="功能目录">' +
      tab('installed', '已安装', installed, 'grid') + tab('available', '发现新功能', !installed, 'compass') + '</div>';
  }
  function featureCard(p, updating) {
    return '<article class="card tappable plugin-card task-row" role="button" tabindex="0" ' + detail(p.id) + '>' +
      pluginGlyph(p) + '<div class="task-copy"><h3>' + esc(title(p)) + '</h3><small>' + esc(sub(p)) +
      '</small></div><span class="section-chip">' + esc(sectionLabel(pluginSection(p))) + '</span>' + status(p, updating) +
      '<span class="task-next">' + svg('next') + '</span></article>';
  }
  function catalogRow({e,installed,canUpdate}) {
    const state = !installed ? stateBadge('安装','get') : canUpdate ? stateBadge('可更新','update') : stateBadge('已安装','off');
    return row(catalog(e.id),pluginGlyph(e),title(e),sub(e),state,'avail-row');
  }
  return { renderHome, renderResults, featureCard, catalogRow, tabs, svg, jump, link, title, iconOf: (p) => icons[p.id] || sectionIcon[pluginSection(p)] || 'grid' };
}
