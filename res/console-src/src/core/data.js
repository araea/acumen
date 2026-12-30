/* 状态拉取与共享数据助手（插件、目录、连接）。 */
import { fetchState, authToken } from './api.js';
import { store, getS, setS } from './store.js';
import { newerEntry, safeRead } from './util.js';

let inflight = null;
let pollTimer = null;
let pollingStarted = false;

// 用一次性定时器代替 setInterval。页面切到后台时不再唤醒 JS 线程，回到前台
// 立即刷新一次并恢复节奏，避免移动端长期驻留控制台造成无效网络与电量消耗。
function schedulePoll(delay = 4000) {
  if (pollTimer) clearTimeout(pollTimer);
  if (document.visibilityState !== 'visible') { pollTimer = null; return; }
  pollTimer = setTimeout(async () => {
    pollTimer = null;
    if (document.visibilityState === 'visible') await refreshState();
    schedulePoll();
  }, Math.max(0, delay));
}

export async function refreshState(force = false) {
  if (inflight) return inflight;
  const s = getS();
  const etag = force ? '' : s.stateEtag;
  inflight = (async () => {
    try {
      const r = await fetchState(etag);
      if (r.status === 304) {
        setS({ stateErr: null, stateAt: Date.now(), booted: true });
        return getS().data;
      }
      setS({ data: r.data, stateEtag: r.etag || '', stateErr: null, stateAt: Date.now(), booted: true });
      return r.data;
    } catch (e) {
      const kind = e && e.status === 401 ? 'unauth' : (e && e.status === 0 ? 'offline' : 'error');
      setS({ stateErr: { kind, message: (e && e.message) || '无法连接知微宿主' }, booted: true });
      return getS().data;
    } finally {
      inflight = null;
    }
  })();
  return inflight;
}

export function startPolling() {
  if (pollingStarted) return;
  pollingStarted = true;
  schedulePoll();
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') {
      refreshState();
      schedulePoll();
    } else if (pollTimer) {
      clearTimeout(pollTimer);
      pollTimer = null;
    }
  });
  window.addEventListener('online', () => { refreshState(); schedulePoll(); });
  window.addEventListener('offline', () => setS({ stateErr: { kind: 'offline', message: '网络已断开，正在等待恢复' } }));
}

/* ---------- 派生数据 ---------- */
export const pluginById = (data, id) => ((data && data.plugins) || []).find((p) => p.id === id) || null;
export const catalogById = (data, id) => ((data && data.catalog) || []).find((e) => e.id === id) || null;
export const featureOf = (pkg, featureId) => ((pkg && pkg.features) || []).find((f) => f.id === featureId) || null;

const updateEntriesCache = new WeakMap();
const EMPTY_ENTRIES = [];
export function updateEntries(data) {
  if (!data) return EMPTY_ENTRIES;
  const cached = updateEntriesCache.get(data);
  if (cached) return cached;
  const installed = new Map((data.plugins || []).map((p) => [p.id, p]));
  const out = [];
  for (const entry of data.catalog || []) {
    const pkg = installed.get(entry.id);
    if (pkg) { if (newerEntry(entry, pkg)) out.push({ kind: 'update', pkg, entry }); }
    else out.push({ kind: 'available', pkg: null, entry });
  }
  updateEntriesCache.set(data, out);
  return out;
}

/* 头像一律走宿主同源代理（/api/avatar），不直连外部或模块地址，避免跨源泄漏与混合内容。 */
function avatarTag(s) {
  // 头像地址变化时（含 satori-wx 登录后补发头像）产生新的缓存版本，避免沿用旧图或旧 404。
  let h = 2166136261 >>> 0;
  for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619) >>> 0; }
  return h.toString(36) + '-' + s.length;
}
export function avatarSrc(c) {
  if (!c || !c.avatar) return '';
  const login = c.login_id || '';
  if (!login) return '';
  const q = 'login_id=' + encodeURIComponent(login) + '&v=' + encodeURIComponent(avatarTag(String(c.avatar)));
  const t = authToken();
  return '/api/avatar?' + q + (t ? '&t=' + encodeURIComponent(t) : '');
}

export function connections(data) {
  return (data && data.satori && data.satori.connections) || [];
}
export const connLive = (c) => !!(c && (c.connected || c.events_live || c.online));
export function platformLabel(c) {
  const p = String((c && (c.platform || (c.connection_id || '').split(':')[0])) || '').toLowerCase();
  if (p === 'red' || p === 'qq' || /qq/.test((c && c.adapter) || '')) return 'QQ';
  if (p === 'wechat' || p === 'wx' || /wx|wechat/.test((c && c.adapter) || '')) return '微信';
  return p ? p.toUpperCase() : '账号';
}
export function platformKey(c) {
  const p = String((c && (c.platform || (c.connection_id || '').split(':')[0])) || '').toLowerCase();
  if (p === 'red' || p === 'qq' || /qq/.test((c && c.adapter) || '')) return 'qq';
  if (p === 'wechat' || p === 'wx' || /wx|wechat/.test((c && c.adapter) || '')) return 'wx';
  return p || 'other';
}

const totalsCache = new WeakMap();
const EMPTY_TOTALS = { plugins: 0, feats: 0, enabled: 0, running: 0, errors: 0, conns: 0, live: 0, failed: 0, unresolved: 0, workerErrors: 0, updateCount: 0, consoleNew: false, coreNew: false };
export function totals(data) {
  if (!data) return EMPTY_TOTALS;
  const cached = totalsCache.get(data);
  if (cached) return cached;
  const plugins = (data && data.plugins) || [];
  let feats = 0, enabled = 0, errors = 0, running = 0;
  for (const p of plugins) for (const f of p.features || []) {
    feats++; if (f.enabled) enabled++; if (f.running) running++;
    if ((f.config_errors || []).length) errors++;
  }
  const conns = connections(data);
  const live = conns.filter(connLive).length;
  const rs = (data && data.receipts_summary) || {};
  const failed = Number(rs.failed || 0), unresolved = Number(rs.unresolved || 0);
  const workerErrors = (data && data.worker_errors) || [];
  const updateCount = updateEntries(data).filter((x) => x.kind === 'update').length;
  const remote = data && data.update_remote;
  let consoleNew = false, coreNew = false;
  if (remote && data) {
    if (remote.console && remote.console.version && data.console_version && remote.console.version !== data.console_version) consoleNew = true;
    if (remote.core && remote.core.version && data.host && remote.core.version !== data.host.version) coreNew = true;
  }
  const out = { plugins: plugins.length, feats, enabled, running, errors, conns: conns.length, live, failed, unresolved, workerErrors: workerErrors.length, updateCount, consoleNew, coreNew };
  totalsCache.set(data, out);
  return out;
}

export function healthTone(data) {
  const t = totals(data);
  if (t.failed > 0 || t.workerErrors > 0 || t.errors > 0) return 'err';
  if (t.unresolved > 0 || (t.conns > 0 && t.live < t.conns)) return 'warn';
  if (t.conns === 0) return 'idle';
  return 'ok';
}

/* 插件用途分区（所有页面统一口径） */
export const SECTION_ORDER = ['ai', 'chat', 'group', 'media', 'feed', 'system'];
export const SECTION_LABEL = { ai: 'AI 与模型', chat: '聊天玩法', group: '群务管理', media: '图片与视频', feed: '资讯与提醒', system: '系统与工具' };
export const SECTION_SHORT = { ai: 'AI 模型', chat: '聊天玩法', group: '群务管理', media: '图片视频', feed: '资讯提醒', system: '系统工具' };
export const SECTION_ICON = { ai: 'sparkle', chat: 'chat', group: 'user', media: 'photo', feed: 'bell', system: 'grid' };
export const SECTION_DESC = {
  ai: '模型接入、AI 房间、供应商与群聊搭话', chat: '点歌、复读、表情包与撤回跟随', group: '迎新守规、自动回复、头衔权限与群聊统计',
  media: '图片处理、视频解析、网页截图与词云', feed: 'AI 资讯、开播提醒与 GLES 业务推送/报表', system: '帮助、更新、频道信息与基础指令工具',
};
export const SECTION_BY_ID = {
  ai_news: 'feed', ambient: 'chat', anti_recall: 'group', autoreply: 'group', channel_info: 'system', echo: 'system',
  essence: 'group', gif: 'media', gles: 'feed', group_title: 'group', help: 'system', image_split: 'media',
  keyword_guard: 'group', live_remind: 'feed', lurker: 'group', markdown: 'media', media: 'media', oai: 'ai',
  qr_scan: 'media', recall: 'chat', repeater: 'chat', song: 'chat', stats: 'group', sticker: 'chat',
  video_parse: 'media', webshot: 'media', welcome: 'group', wordcloud: 'media', update: 'system',
};
export const sectionOf = (x) => (x && (SECTION_BY_ID[x.id] || (SECTION_LABEL[x.section] ? x.section : 'system'))) || 'system';
export const sectionLabel = (k) => SECTION_LABEL[k] || '其他';
export const sectionShort = (k) => (k === 'all' ? '全部' : (SECTION_SHORT[k] || SECTION_LABEL[k] || '其他'));
export const sectionIcon = (k) => SECTION_ICON[k] || 'grid';

export const PERM_LABELS = {
  send_message: '发送群聊和私聊消息', send_file: '发送图片与文件', message_read: '读取收到的消息',
  member_read: '读取群成员信息', history_read: '检索历史聊天记录', group_action: '执行群管理动作（禁言、改头衔等）',
  recall_message: '撤回消息', broadcast: '主动发送通知', schedule: '定时执行任务', matcher: '按关键词自动响应消息',
  service: '向其他插件提供能力', kv: '保存自己的运行数据', log: '写入运行日志', network: '访问外部网络',
  screenshot: '截取网页画面', notify: '发送系统通知', satori_read: '读取平台账号信息',
  command_proxy: '代为执行指令', plugin_admin: '管理插件', config_read: '读取配置', config_write: '写入配置',
};
export const permLabel = (p) => PERM_LABELS[p] || '其他能力';

export const MODULE_LABELS = { auto: '自动跟随模块', satori_qq: '知弦（QQ 模块）', satori_wx: '知言（微信模块）' };

export function monogramColor(id) {
  let h = 0; for (const ch of String(id || '')) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
  return h % 6;
}
export function readRecent() { return safeRead('acumen_recent', []).filter((x) => x && x.id); }
