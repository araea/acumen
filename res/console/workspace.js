// 首页、功能列表与搜索共用同一个操作模型。搜索只索引说明，不读取用户填写的值。
function createWorkspace({ store, esc, pluginSection, sectionLabel, pluginHasErrors, pluginAllDisabled,
  updateEntries, recentPlugins, installedForEntry, pluginListSort, proTerms, proNfkc }) {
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
    ['外观与字号', '浅色、深色或跟随系统', 'moon', 'settings', 'general', '主题 夜间 暗色 亮色 字体 大小'],
    ['使用范围', '管理哪些群和成员可以使用', 'user', 'settings', 'scopes', '权限 黑名单 白名单 管理员'],
    ['更新', '检查机器人和功能的新版本', 'update', 'updates', '', '升级 自动更新'],
    ['消息送达与运行状态', '查看未送达的消息、连接和故障', 'pulse', 'recovery', '', '恢复 失败 发送 重启 诊断'],
    ['后台任务', '查看进度、取消或重试任务', 'clock', 'jobs', '', '排队'],
    ['记忆', '搜索聊天记录', 'history', 'memory', '', '历史 记录'],
    ['备份与还原', '找回之前的设置', 'archive', 'backups', '', '回退 恢复'],
    ['迁移旧实例', '从原目录导入数据', 'swap', 'migrate', '', '搬家'],
    ['运行日志', '查看机器人最近的运行记录', 'terminal', 'logs', '', '调试 日志'],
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
    return group(recent.length ? '最近与常用' : '常用功能', choices.join('') ||
      row(jump('available'), glyph('compass','ai'), '发现新功能', '从目录中选择适合你的功能'), link('installed', '全部功能'));
  }

  function renderHome() {
    const d = store.data;
    if (store.query.trim()) return renderResults();
    const conns = d.satori?.connections || [];
    const live = conns.filter(c => c.online && c.events_live).length;
    const accounts = d.host.satori_accounts;
    const unconfigured = !live && accounts === 0;
    const errors = d.plugins.filter(pluginHasErrors);
    const enabled = d.plugins.filter(p => !pluginAllDisabled(p)).length;
    const failed = Number(d.receipts_summary?.failed || 0);
    const pending = Number(d.receipts_summary?.unresolved || 0);
    const jobs = d.jobs?.counts || {};
    const active = Number(jobs.running || 0) + Number(jobs.queued || 0);
    const updates = updateEntries().length;
    let heading, hint, action, button;
    if (!live) {
      heading = unconfigured ? '连接你的机器人' : accounts ? '机器人暂时离线' : '连接机器人';
      hint = unconfigured ? '添加聊天账号，让知微在群里收发消息。' : '检查账号和连接地址，连上后就能收发消息。';
      action = jump('settings', 'connections');
      button = unconfigured ? '添加账号' : '连接设置';
    } else if (errors.length) {
      heading = errors.length + ' 项功能需要设置';
      hint = '先检查「' + title(errors[0]) + '」的配置。';
      action = detail(errors[0].id);
      button = '检查设置';
    } else if (!enabled) {
      heading = '添加第一个功能';
      hint = '从欢迎新人到群聊互动，挑选你需要的功能。';
      action = jump(d.plugins.length ? 'installed' : 'available');
      button = '选择功能';
    } else {
      heading = '机器人在线';
      hint = live + ' 个账号在线，' + enabled + ' 项功能已启用';
      action = jump('installed');
      button = '管理功能';
    }
    const lead = '<section class="home-lead"><div class="lead-copy"><h2>' + esc(heading) + '</h2><p>' + esc(hint) + '</p>' +
      '<button class="lead-action" ' + action + '>' + button + svg('arrow') + '</button></div></section>';
    const alert = (failed ? row('data-action="go-failed"', glyph('chat','alert'), failed + ' 条消息未送达', '点这里查看原因、核对或忽略', '<span>去处理</span>', 'work-alert') : '') +
      (pending ? row('data-action="go-unresolved"', glyph('clock','system'), '正在核对 ' + pending + ' 条消息', '自动核对发送结果，无需你确认', '<span class="state-off">核对中</span>', 'work-info') : '');
    const activity = [
      row(jump('settings','connections'), glyph('plug','chat'), '机器人账号', '', stateBadge(live ? live + ' 个在线' : unconfigured ? '未添加' : '未连接', live ? 'on' : 'off')),
      row(jump('jobs'), glyph('clock','system'), '后台任务', '', active ? stateBadge(active + ' 项进行中','on') : stateBadge('空闲','off')),
      row(jump('updates'), glyph('update','ai'), '版本更新', '', updates ? stateBadge(updates + ' 项可更新','update') : stateBadge('检查更新','off')),
      row(jump('recovery'), glyph('pulse','feed'), '运行与诊断', '', stateBadge('查看详情','off')),
    ].join('');
    return '<div class="page home-page">' + lead + (alert ? '<div class="work-list home-alerts">' + alert + '</div>' : '') +
      '<div class="home-columns">' + homeChoices(d.plugins) + group('机器人管理', activity) + '</div></div>';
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
  return { renderHome, featureCard, catalogRow, tabs, svg, jump, link, title, iconOf: (p) => icons[p.id] || sectionIcon[pluginSection(p)] || 'grid' };
}
