/* 消息与事件：类型归类、会话/平台标签、把群事件转成人话、分段摘要与导出文本。 */
import { norm } from '../core/util.js';

const p2 = (n) => String(n).padStart(2, '0');

export function eventCategory(e) {
  const k = (e && e.kind) || 'event';
  if (k === 'message') return 'chat';
  if (k === 'outbound') return 'outbound';
  return 'event';
}
export function eventPlatformLabel(platform) {
  const p = String(platform || '').toLowerCase();
  if (p === 'red' || p === 'qq') return 'QQ';
  if (p === 'wechat' || p === 'wx') return '微信';
  return platform ? String(platform) : '';
}
export function eventPlatformMatch(e, wanted) {
  if (!wanted) return true;
  const p = String(e.platform || '').toLowerCase();
  const list = wanted === 'qq' ? ['qq', 'red'] : wanted === 'wechat' ? ['wechat', 'wx'] : [wanted];
  return list.includes(p);
}
export function eventConversationLabel(e) {
  const gid = String(e.group_id || '');
  if (gid) return e.group_name || ('群 ' + gid);
  const cid = String(e.channel_id || '');
  if (cid) return '私聊 · ' + cid.replace(/^private:/, '');
  return '未知会话';
}
export function eventGroupOptions(list) {
  const map = new Map();
  for (const e of list) {
    const gid = String(e.group_id || ''), cid = String(e.channel_id || '');
    const key = gid || cid;
    if (!key) continue;
    let cur = map.get(key);
    if (!cur) { cur = { key, name: gid ? (e.group_name || ('群 ' + gid)) : ('私聊 · ' + cid.replace(/^private:/, '')), named: !!e.group_name, count: 0 }; map.set(key, cur); }
    else if (gid && e.group_name && !cur.named) { cur.name = e.group_name; cur.named = true; }
    cur.count += 1;
  }
  return Array.from(map.values()).sort((a, b) => b.count - a.count || a.name.localeCompare(b.name, 'zh'));
}
export function eventTime(ms) {
  const n = Number(ms || 0);
  if (!n) return '—';
  const d = new Date(n);
  if (Number.isNaN(d.getTime())) return '—';
  const now = new Date();
  const time = p2(d.getHours()) + ':' + p2(d.getMinutes()) + ':' + p2(d.getSeconds());
  const sameDay = d.getFullYear() === now.getFullYear() && d.getMonth() === now.getMonth() && d.getDate() === now.getDate();
  return sameDay ? time : (p2(d.getMonth() + 1) + '/' + p2(d.getDate()) + ' ' + time);
}
export function humanDuration(ms) {
  const n = Number(ms || 0);
  if (!Number.isFinite(n) || n <= 0) return '';
  const sec = ms >= 1000 ? Math.round(n / 1000) : Math.round(n);
  if (sec < 60) return sec + ' 秒';
  if (sec < 3600) return (sec < 600 ? Math.round(sec / 60) : Math.floor(sec / 60)) + ' 分钟';
  if (sec < 86400) { const h = sec / 3600; return (Math.abs(h - Math.round(h)) < 0.05 ? Math.round(h) : h.toFixed(1)) + ' 小时'; }
  return (Math.round((sec / 86400) * 10) / 10) + ' 天';
}

const SEG_LABELS = {
  image: ['图片', 'image'], face: ['表情', 'face'], video: ['视频', 'play'], audio: ['语音', 'note'],
  file: ['文件', 'archive'], forward: ['合并转发', 'swap'], at: ['@提及', 'user'], quote: ['引用', 'history'],
  reply: ['回复', 'history'], card: ['卡片', 'grid'], json: ['卡片', 'grid'], link: ['链接', 'arrow'],
  markdown: ['Markdown', 'book'], button: ['按钮', 'grid'],
};
const SEG_CACHE = new WeakMap();
export function eventSegments(e) {
  if (e && typeof e === 'object') { const hit = SEG_CACHE.get(e); if (hit) return hit; }
  const segs = Array.isArray(e.segments) ? e.segments : [];
  const counts = new Map();
  for (const raw of segs) {
    const k = String(raw || '');
    if (!k || k === 'text') continue;
    const item = SEG_LABELS[k] || [k, 'grid'];
    const cur = counts.get(k) || { label: item[0], icon: item[1], n: 0 };
    cur.n += 1; counts.set(k, cur);
  }
  const out = Array.from(counts.values());
  if (e && typeof e === 'object') SEG_CACHE.set(e, out);
  return out;
}
export function eventSegmentsText(e) {
  const segs = Array.isArray(e.segments) ? e.segments : [];
  const labels = { image: '图片', face: '表情', video: '视频', audio: '语音', file: '文件', forward: '合并转发', at: '@提及', quote: '引用' };
  const out = [];
  for (const s of segs) { const k = String(s || ''); if (k && k !== 'text') out.push(labels[k] || k); }
  return out.length ? '[' + out.join(' / ') + ']' : '';
}

const INFO_CACHE = new WeakMap();
export function eventInfo(e) {
  if (e && typeof e === 'object') { const hit = INFO_CACHE.get(e); if (hit) return hit; }
  const out = computeEventInfo(e);
  if (e && typeof e === 'object') INFO_CACHE.set(e, out);
  return out;
}
function computeEventInfo(e) {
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

export function cleanEventText(raw) {
  let text = String(raw || '');
  if (!text) return '';
  if (/<\/?[a-z][^>]*>/i.test(text)) text = text.replace(/<[^>]*>/g, ' ').replace(/\s+/g, ' ').trim();
  return text;
}
export function eventCopyLine(e) {
  const info = eventInfo(e);
  const time = eventTime(e.ts);
  const plat = eventPlatformLabel(e.platform);
  const conv = eventConversationLabel(e);
  const head = '[' + time + ']' + (plat ? ' [' + plat + ']' : '') + ' [' + conv + '] [' + info.badge + ']';
  if (e.kind === 'message' || e.kind === 'outbound') return head + ' ' + (e.kind === 'outbound' ? (e.feature || '机器人') : (e.user_name || e.user_id || '未知成员')) + '：' + (cleanEventText(e.text) || eventSegmentsText(e));
  return head + ' ' + [info.title, info.quote, info.note].filter(Boolean).join(' · ');
}
export function eventHay(e) {
  const meta = e.meta ? JSON.stringify(e.meta) : '';
  return norm([cleanEventText(e.text), e.group_name, e.group_id, e.channel_id, e.user_name, e.user_id, e.operator_name, e.operator_id, e.target_name, e.target_id, e.title, e.feature, e.topic, eventPlatformLabel(e.platform), meta].join(' '));
}
export function filterEvents(events, { q, filter, group, platform, terms }) {
  const out = [];
  for (let i = 0; i < events.length; i++) {
    const e = events[i];
    if (filter !== 'all' && eventCategory(e) !== filter) continue;
    if (group && String(e.group_id || '') !== group && String(e.channel_id || '') !== group) continue;
    if (!eventPlatformMatch(e, platform)) continue;
    if (terms.length) {
      const hay = e._hay || (e._hay = eventHay(e));
      let ok = true;
      for (let j = 0; j < terms.length; j++) if (hay.indexOf(terms[j]) < 0) { ok = false; break; }
      if (!ok) continue;
    }
    out.push(e);
  }
  return out;
}
