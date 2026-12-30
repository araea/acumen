/* 插件配置 schema 领域逻辑：默认值合并、控件推断、子表结构、联动、模板变量、校验与脏检查。纯函数。 */
import { norm } from '../core/util.js';

export const clone = (v) => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)));

export function stable(v) {
  if (v === undefined) return '"__undef__"';
  if (v === null || typeof v !== 'object') return JSON.stringify(v);
  if (Array.isArray(v)) return '[' + v.map(stable).join(',') + ']';
  return '{' + Object.keys(v).sort().map((k) => JSON.stringify(k) + ':' + stable(v[k])).join(',') + '}';
}

export function getPath(obj, path) {
  let cur = obj;
  for (let i = 0; i < path.length; i++) {
    if (cur === null || cur === undefined || typeof cur !== 'object') return undefined;
    cur = cur[path[i]];
  }
  return cur;
}
export function setPath(obj, path, val) {
  let cur = obj;
  for (let i = 0; i < path.length - 1; i++) {
    const k = path[i];
    const nextIsIdx = typeof path[i + 1] === 'number';
    if (cur[k] === null || typeof cur[k] !== 'object') cur[k] = nextIsIdx ? [] : {};
    cur = cur[k];
  }
  cur[path[path.length - 1]] = val;
}
export function delPath(obj, path) {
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

export function schemaMergedConfig(schema, config) {
  const out = clone(config || {});
  const mergeNested = (defVal, curVal) => {
    if (defVal && typeof defVal === 'object' && !Array.isArray(defVal)) {
      const obj = (curVal && typeof curVal === 'object' && !Array.isArray(curVal)) ? curVal : {};
      const res = {};
      for (const k of Object.keys(defVal)) res[k] = mergeNested(defVal[k], obj[k]);
      for (const k of Object.keys(obj)) if (!(k in res)) res[k] = obj[k];
      return res;
    }
    return curVal === undefined ? clone(defVal) : curVal;
  };
  for (const field of schema || []) {
    if (field.kind === 'table') {
      const def = (field.default && typeof field.default === 'object' && !Array.isArray(field.default)) ? field.default : {};
      if (field.widget === 'kv' || field.key === 'custom' || field.key === 'groups' || field.key === 'providers') {
        if (out[field.key] === undefined) out[field.key] = clone(field.default || {});
        continue;
      }
      out[field.key] = mergeNested(def, out[field.key]);
    } else if (out[field.key] === undefined && field.default !== undefined) {
      out[field.key] = clone(field.default);
    }
  }
  return out;
}
export const draftConfig = (pkg, feature) => schemaMergedConfig(pkg.config_schema || [], feature.config || {});

const KEY_LABELS = {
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
export const humanizeKey = (key) => KEY_LABELS[key] || key;

export function fieldLabel(field) {
  const l = String(field.label || '').trim();
  if (!l || l === field.key || /^[a-z0-9_]+$/.test(l)) return humanizeKey(field.key);
  return l;
}

const CHOICE_DICT = {
  auto: '自动', selected: '精选', all: '全部', normal: '适中', low: '低', high: '高', max: '最高', medium: '中',
  off: '关闭', light: '浅色', dark: '深色', staff: '管理员与号主', admin: '仅管理员', owner: '仅号主', any: '所有人',
  remind: '仅提醒', recall: '撤回消息', mute: '禁言', recall_mute: '撤回并禁言',
  relax: 'Relax 慢速（省钱）', fast: 'Fast 快速', turbo: 'Turbo 极速',
  file: '文件发送', voice: '语音条发送', video: '视频发送', both: '两种都发',
  bubble: '聊天气泡', forward: '合并转发', card: '卡片图片', text: '纯文本', image: '图片卡片',
  random: '随机', fixed: '固定', mention: '群里 @ 提醒', private: '私聊提醒',
  minimal: '极简', xhigh: '极高', none: '无', standard: '标准', high_contrast: '高对比度',
};
export function choiceLabel(field, c) {
  const map = field && field.choice_labels;
  if (map && typeof map === 'object' && map[c] !== undefined && map[c] !== null) return String(map[c]);
  const dict = CHOICE_DICT;
  return dict[c] !== undefined ? dict[c] : String(c);
}

export function unitFor(field) {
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
export function humanDuration(field, val) {
  if (field.kind !== 'int' && field.kind !== 'float') return '';
  const n = Number(val);
  if (!Number.isFinite(n) || n <= 0) return '';
  const u = unitFor(field);
  let sec = null;
  if (u === '秒' || /_seconds$/.test(field.key)) sec = n;
  else if (u === '分钟' || /_minutes$/.test(field.key)) sec = n * 60;
  else if (u === '小时' || /_hours$/.test(field.key)) sec = n * 3600;
  else if (u === '天' || /_days$/.test(field.key)) { if (n < 60) return ''; return '约合 ' + Math.round(n / 30) + ' 个月'; }
  if (sec === null || sec < 60) return '';
  const fmt = (s) => { const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60), r = s % 60; const p = []; if (d) p.push(d + ' 天'); if (h) p.push(h + ' 小时'); if (m) p.push(m + ' 分钟'); if (r && !d && !h) p.push(r + ' 秒'); return p.slice(0, 3).join(' '); };
  return '约合 ' + fmt(sec);
}
export const isTimeStr = (s) => typeof s === 'string' && /^([01]?\d|2[0-3]):[0-5]\d(:[0-5]\d)?$/.test(s.trim());
export function normTimeInput(v, keepSec) {
  const s = String(v || '').trim();
  if (!isTimeStr(s)) return null;
  const p = s.split(':');
  const hh = p[0].padStart(2, '0'), mm = p[1], ss = p[2] || '00';
  if (keepSec || p[2] !== undefined) return hh + ':' + mm + ':' + ss;
  return hh + ':' + mm;
}

export function widgetType(field, val, feature) {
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
    if (/(_time|_start|_end)$/.test(key) && (isTimeStr(val || '') || /^(quiet_|daily_|weekly_|monthly_|hot_topics_)/.test(key))) return 'time';
    return 'string';
  }
  if (k === 'list') {
    if (w === 'templates') return 'templates';
    const arr = Array.isArray(val) ? val : [];
    if (w === 'choice-chips') return 'choice-chips';
    if (w === 'targets') return 'targets';
    if (w === 'groups') return 'groups';
    if (w === 'users') return 'users';
    if (w === 'chips') return 'chips';
    if (field.choices && field.choices.length) return 'choice-chips';
    if (key === 'rules') return 'rules';
    if (key === 'targets') return 'targets';
    if (/^(brief_times|period_times)$/.test(key) || /_times$/.test(key) || (arr.length && arr.every(isTimeStr))) return 'time-list';
    if (w === 'urls' || key === 'feeds') return 'urls';
    if (arr.some((x) => x && typeof x === 'object')) return 'obj-list';
    return 'chips';
  }
  if (k === 'table') return w === 'kv' ? 'kv-override' : 'sub-object';
  return 'string';
}

const WELCOME_GROUP_SUBS = ['join_enabled', 'join_text', 'images', 'leave_enabled', 'leave_text', 'kicked_text', 'verify_enabled', 'verify_mode', 'answers', 'approve_enabled', 'keywords'];
const LURKER_GROUP_SUBS = ['days', 'min_messages', 'newcomer_days', 'exempt'];
export const KNOWN_GROUP_SUBS = { welcome: WELCOME_GROUP_SUBS, lurker: LURKER_GROUP_SUBS };
export function knownOverride(feature, fieldKey) { return (feature === 'lurker' || feature === 'welcome') && fieldKey === 'groups'; }

/* 复杂表的子字段推断（welcome / lurker / providers 等），沿用原有中文文案。 */
export function subSchema(tablePath, subKey, val, topField, feature = '') {
  const topKey = tablePath[0];
  const sc = { key: subKey, label: humanizeKey(subKey), kind: 'string', default: val === undefined ? '' : val, description: '', choices: [], widget: '', depends: null };
  if (typeof val === 'boolean') { sc.kind = 'bool'; sc.default = val; }
  else if (typeof val === 'number') { sc.kind = Number.isInteger(val) ? 'int' : 'float'; sc.default = val; }
  else if (Array.isArray(val)) { sc.kind = 'list'; sc.default = val.slice(); }
  else if (val && typeof val === 'object') { sc.kind = 'table'; sc.default = clone(val); }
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
      if (subKey === 'mode') { sc.kind = 'enum'; sc.label = '验证方式'; sc.choices = ['any', 'answer', 'code', 'math']; sc.choice_labels = { any: '说任意一句话', answer: '发出口令', code: '回随机验证码', math: '算一道加法' }; }
      if (subKey === 'answers') chips('口令候选（任意一条命中即通过）');
      if (subKey === 'timeout_seconds') { sc.kind = 'int'; sc.label = '验证时限'; sc.unit = '秒'; sc.min = 5; sc.max = 86400; }
      if (subKey === 'attempts') { sc.kind = 'int'; sc.label = '最多答错次数（0 不限）'; sc.unit = '次'; sc.min = 0; sc.max = 20; }
      if (subKey === 'remind_seconds') chips('倒计时提醒时间点', 'chips');
      if (subKey === 'remind_merge_seconds') { sc.kind = 'int'; sc.label = '提醒合并窗口'; sc.unit = '秒'; sc.min = 0; sc.max = 120; }
      if (subKey === 'action') { sc.kind = 'enum'; sc.label = '未通过处理'; sc.choices = ['record', 'kick', 'mute']; sc.choice_labels = { record: '只记录留档', kick: '移出群聊', mute: '禁言' }; }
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
      if (['join_enabled', 'leave_enabled', 'verify_enabled', 'approve_enabled', 'enabled', 'image'].includes(subKey)) {
        sc.kind = 'tri';
        sc.label = { join_enabled: '进群欢迎开关', leave_enabled: '退群送别开关', verify_enabled: '入群验证开关', approve_enabled: '申请审批开关', enabled: '本群欢迎总开关', image: '本群配图开关' }[subKey];
      }
      if (['join_text', 'leave_text', 'kicked_text', 'text'].includes(subKey)) {
        sc.kind = 'text-tri';
        sc.label = { join_text: '本群欢迎词', leave_text: '本群主动退群文案', kicked_text: '本群被移出文案', text: '本群欢迎文案' }[subKey];
      }
      if (subKey === 'images') chips('本群欢迎配图');
      if (subKey === 'verify_mode') { sc.kind = 'enum'; sc.label = '本群验证方式'; sc.choices = ['any', 'answer', 'code', 'math']; sc.choice_labels = { any: '任意消息', answer: '口令', code: '验证码', math: '加法题' }; }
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
      if (labels[subKey]) { if (subKey === 'escalate') sc.kind = 'bool'; else { sc.kind = 'int'; sc.unit = labels[subKey][1]; } sc.label = labels[subKey][0]; }
      if (subKey === 'mode') { sc.kind = 'enum'; sc.label = '提醒方式'; sc.choices = ['mention', 'digest', 'private', 'mention_private', 'digest_private']; sc.choice_labels = { mention: '群里 @ 每个人', digest: '群里一条不 @', private: '只私聊', mention_private: '群里 @ 并私聊', digest_private: '群里一条并私聊' }; }
      if (subKey === 'text') tpl('群里 @ 时说的话');
      if (subKey === 'digest_text') tpl('群里一条（不 @）时说的话');
      if (subKey === 'private_text') tpl('私聊时说的话');
    } else if (topKey === 'auto') {
      const labels = { max_kicks: ['每群一次最多移出', '人'], max_ratio: ['人数异常上限', '%'], time: ['每天几点检查', ''], warn: ['先提醒再移出', ''], enabled: ['启用自动清理', ''], announce: ['做完在群里说一声', ''] };
      if (labels[subKey]) { if (['warn', 'enabled', 'announce'].includes(subKey)) sc.kind = 'bool'; else if (subKey === 'time') { sc.kind = 'string'; sc.widget = 'time'; } else { sc.kind = 'int'; sc.unit = labels[subKey][1]; } sc.label = labels[subKey][0]; }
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
  if (topKey === 'groups' && tablePath[1] !== undefined && feature !== 'welcome' && feature !== 'lurker') sc.omitIfEmpty = true;
  if (subKey === 'windows' && Array.isArray(val)) { sc.label = '时间段列表'; sc.placeholder = '09:00-12:00'; }
  if (subKey === 'weekdays' && Array.isArray(val)) { sc.label = '生效星期（1=周一 … 7=周日）'; sc.placeholder = '如 1,2,3,4,5'; }
  if (subKey === 'keep' && Array.isArray(val)) sc.label = '只保留包含这些关键字的模型';
  if (subKey === 'drop' && Array.isArray(val)) sc.label = '排除包含这些关键字的模型';
  if (subKey === 'providers' && Array.isArray(val)) { sc.label = '供应商顺序'; sc.widget = 'chips'; }
  if (subKey === 'mode' && sc.kind !== 'enum' && (subKey in (topField && topField.default || {}))) sc.kind = 'string';
  return sc;
}

export function evalDeps(draft, dep, schema) {
  if (!dep) return { met: true, reason: '' };
  if (Array.isArray(dep)) { for (const d of dep) { const r = evalDeps(draft, d, schema); if (!r.met) return r; } return { met: true, reason: '' }; }
  if (typeof dep !== 'object') return { met: true, reason: '' };
  if (Array.isArray(dep.all)) { for (const d of dep.all) { const r = evalDeps(draft, d, schema); if (!r.met) return r; } return { met: true, reason: '' }; }
  if (Array.isArray(dep.any)) {
    const rs = dep.any.map((d) => evalDeps(draft, d, schema));
    if (rs.some((r) => r.met)) return { met: true, reason: '' };
    return { met: false, reason: rs.map((r) => r.reason).filter(Boolean).join(' 或 ') || '未满足联动条件' };
  }
  const key = dep.key;
  if (!key) return { met: true, reason: '' };
  const cur = draft ? draft[key] : undefined;
  const depField = (schema || []).find((f) => f.key === key);
  const depLabel = depField ? fieldLabel(depField) : humanizeKey(key);
  const eqVal = dep.equals !== undefined ? dep.equals : dep.eq;
  if (dep.not_equals !== undefined && stable(cur) === stable(dep.not_equals)) return { met: false, reason: '当「' + depLabel + '」不等于 ' + String(dep.not_equals) + ' 时生效（当前不生效）' };
  const inArr = Array.isArray(dep.in) ? dep.in : (Array.isArray(dep.values) ? dep.values : null);
  if (inArr && !inArr.some((x) => stable(x) === stable(cur))) return { met: false, reason: '需将「' + depLabel + '」设为 ' + inArr.map((x) => choiceLabel(depField || { key }, x)).join(' / ') + ' 时才生效' };
  if (eqVal !== undefined) {
    if (stable(cur) === stable(eqVal)) return { met: true, reason: '' };
    let reason;
    if (eqVal === true) reason = '需先开启「' + depLabel + '」';
    else if (eqVal === false) reason = '需先关闭「' + depLabel + '」';
    else reason = '需将「' + depLabel + '」设为「' + choiceLabel(depField || { key }, eqVal) + '」';
    return { met: false, reason };
  }
  return { met: !!cur, reason: !!cur ? '' : '需先开启「' + depLabel + '」' };
}

const WIDE_WIDGETS = ['chips', 'choice-chips', 'groups', 'users', 'targets', 'live-targets', 'time-list', 'rules', 'obj-list', 'kv-override', 'sub-object', 'urls', 'templates', 'text', 'secret'];
export function fieldIsWide(field, value, feature) {
  const wt = widgetType(field, value, feature);
  return WIDE_WIDGETS.includes(wt) || field.kind === 'list' || field.kind === 'table' || field.kind === 'text';
}

export function groupFields(fields) {
  const order = [], map = new Map();
  for (const f of fields) {
    const sec = (f.section && String(f.section).trim()) || '常用设置';
    if (!map.has(sec)) { map.set(sec, []); order.push(sec); }
    map.get(sec).push(f);
  }
  return order.map((sec) => ({ sec, items: map.get(sec) }));
}

export function effectTag(field) {
  return /(^|_)(port|bind_addr|listen|work_dir|data_dir)$/.test(field.key || '') ? '重启后生效' : '';
}

export const TPL_VARS = [
  ['{at}', '@小明'], ['{name}', '新伙伴'], ['{group}', '本群'], ['{days}', '7'], ['{deadline}', '周五 20:00'],
  ['{count}', '3'], ['{names}', '小明、阿华'], ['{action}', '撤回消息'], ['{rid}', '123456'], ['{title}', '今日热点'],
];
export function templateVars(field, str, feature) {
  const feat = feature || '';
  if (feat === 'live_remind' && (field.key === 'start_text' || field.key === 'end_text')) return [['{name}', '小鹿']];
  if (feat === 'keyword_guard' && field.key === 'notice') return [['{at}', '@小明'], ['{keyword}', '加微信'], ['{action}', '撤回并提醒'], ['{duration}', '10 分钟']];
  if (feat === 'welcome') return [['{at}', '@新伙伴'], ['{name}', '小林'], ['{group}', '本群'], ['{user_id}', '10001'], ['{greeting}', '晚上好'], ['{timeout}', '5 分钟'], ['{remaining}', '1 分钟'], ['{task}', '发送「答案」'], ['{answer}', '答案'], ['{punish}', '移出群聊'], ['{chances}', '（还能再试 2 次）'], ['{operator}', '管理员'], ['{face:14}', '😊'], ['{image}', '配图'], ['{avatar}', '头像']];
  if (feat === 'lurker') return [['{at}', '@小林'], ['{names}', '小林、阿华'], ['{days}', '30'], ['{deadline}', '12 月 26 日'], ['{grace}', '3'], ['{count}', '12'], ['{group}', '本群']];
  const text = (field.description || '') + ' ' + (str || '');
  return TPL_VARS.filter(([tok]) => text.includes(tok));
}
export function renderTemplate(tpl, vars) {
  let s = String(tpl || '');
  for (const [tok, sample] of vars) s = s.split(tok).join(sample);
  return s;
}

/* 脏键：草稿与基线按稳定序列化比较。 */
export function featureDirtyKeys(pkg, featureId, draft, base) {
  if (!draft) return [];
  const orig = base || {};
  const keys = new Set(Object.keys(orig).concat(Object.keys(draft)));
  const out = [];
  for (const k of keys) {
    if (draft[k] === undefined && orig[k] === undefined) continue;
    if (stable(draft[k]) !== stable(orig[k])) out.push(k);
  }
  return out;
}

/* 前端校验 + 清理（空规则、live_remind 目标）。返回 {errors, working}。 */
export function validateFeature(pkg, featureId, rawDraft, base) {
  const schema = pkg.config_schema || [];
  const errors = {};
  const working = clone(rawDraft || {});
  const fid = featureId;
  for (const field of schema) {
    const key = field.key, val = working[key];
    if (field.required && (val === undefined || val === null || val === '')) { errors[key] = '必填项，请填写'; continue; }
    if (field.kind === 'list' && !Array.isArray(val)) { errors[key] = '需要列表'; continue; }
    if (field.kind === 'table' && (typeof val !== 'object' || val === null || Array.isArray(val))) { errors[key] = '需要键值表'; continue; }
    if (field.kind === 'int' || field.kind === 'float') {
      const n = Number(val);
      if (!Number.isFinite(n)) { errors[key] = '需要数字'; continue; }
      if (field.min !== undefined && field.min !== null && n < field.min) { errors[key] = '不能小于 ' + field.min; continue; }
      if (field.max !== undefined && field.max !== null && n > field.max) { errors[key] = '不能大于 ' + field.max; continue; }
    }
  }
  if (Array.isArray(working.rules)) {
    working.rules = working.rules.filter((r) => (typeof r === 'string' ? r.trim() !== '' : !!(r && String(r.match || r.keyword || '').trim())));
  }
  if (fid === 'live_remind' && Array.isArray(working.targets)) {
    for (let i = 0; i < working.targets.length; i++) {
      const t = working.targets[i];
      if (!t || !String(t.group || '').trim()) { errors.targets = '第 ' + (i + 1) + ' 个推送群未填群号'; continue; }
      const sts = Array.isArray(t.streamers) ? t.streamers.filter((s) => s && String(s.rid || '').trim()) : [];
      if (!sts.length) errors.targets = '第 ' + (i + 1) + ' 个目标至少要填 1 个主播（直播间号/抖音号），留空不监控';
      else working.targets[i] = { group: String(t.group).trim(), streamers: sts.map((s) => { const o = { rid: String(s.rid).trim() }; if (s.name && String(s.name).trim()) o.name = String(s.name).trim(); return o; }) };
    }
  }
  return { errors, working };
}

export function diffSummary(pkg, featureId, draft, base) {
  const f = (pkg.features || []).find((x) => x.id === featureId);
  const orig = base || (f && f.config) || {};
  const schema = pkg.config_schema || [];
  const keys = Array.from(new Set(Object.keys(orig).concat(Object.keys(draft || {}))));
  const changed = keys.filter((k) => stable(orig[k]) !== stable((draft || {})[k]));
  const fmt = (v, key) => {
    if (typeof v === 'boolean') return v ? '开启' : '关闭';
    if (key && /secret|key|token|cookie|password/i.test(key) && typeof v === 'string' && v.length > 8 && v !== '********') return v.slice(0, 3) + '…（已脱敏）';
    if (v === undefined) return '（未设置）';
    if (v === '') return '（空）';
    if (Array.isArray(v)) return v.length ? (v.slice(0, 3).map((x) => typeof x === 'object' ? (x.match || x.name || x.id || x.group || '项') : String(x)).join('、') + (v.length > 3 ? ' 等 ' + v.length + ' 项' : '')) : '空列表';
    if (typeof v === 'object') return v === null ? '空' : ('{' + Object.keys(v).slice(0, 4).join('、') + (Object.keys(v).length > 4 ? '…' : '') + '}（' + Object.keys(v).length + ' 项）');
    return String(v);
  };
  return changed.map((k) => {
    const fld = schema.find((s) => s.key === k);
    return { key: k, label: fld ? fieldLabel(fld) : k, before: fmt(orig[k], k), after: fmt((draft || {})[k], k) };
  });
}

/* 命令与目标解析小工具（指令速查 / targets 共用）。 */
export const platShort = (plat) => ((plat === 'wechat' || plat === 'wx') ? '微信' : ((plat === 'red' || plat === 'qq') ? 'QQ' : (plat || 'QQ')));
export function parseTarget(raw, defaultPlat) {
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

export function normalizeQueryText(s) { return norm(s); }
