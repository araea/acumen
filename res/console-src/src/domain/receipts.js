/* 发送回执：失败原因归类、人话解释、建议、消息预览与脱敏诊断文本。 */
import { cnTime, fmtWhen } from '../core/util.js';

export function platformName(p) {
  const s = String(p || '').toLowerCase();
  if (s === 'red' || s === 'qq') return 'QQ';
  if (s === 'wechat' || s === 'wx') return '微信';
  return p ? String(p) : '平台';
}

export function featureDisplayName(feature, data) {
  const id = String(feature || '').trim();
  const pkg = id ? ((data && data.plugins) || []).find((p) => p.id === id || (p.features || []).some((f) => f.id === id)) : null;
  if (pkg && pkg.display_name) return pkg.display_name;
  return id ? '功能 ' + id : '消息发送';
}

export function receiptTarget(r) {
  const plat = platformName(r.platform);
  const raw = String(r.group_id || r.channel_id || '').trim();
  if (!raw) return plat;
  if (raw.startsWith('private:')) return plat + ' 私聊 ' + raw.slice(8);
  if (raw.endsWith('@chatroom')) return plat + ' 群 ' + raw.replace(/@chatroom$/, '');
  if (r.group_id) return plat + ' 群 ' + raw;
  if (/^\d+$/.test(raw)) return plat + ' 会话 ' + raw;
  return plat + ' ' + raw;
}

export function receiptStatusLabel(st) {
  return ({ sent: '已确认送达', failed: '未送达', pending: '核对中', unknown: '核对中', unverified: '已停止自动核对' })[st] || '核对中';
}

export function receiptPreviewText(r) {
  const raw = String((r && r.text) || '').trim();
  if (!raw) return '';
  let clean;
  if (raw.startsWith('__file__:')) {
    const name = raw.slice(9).trim();
    const kind = String((r && r.media_kind) || '').toLowerCase();
    const label = kind === 'img' ? '图片' : kind === 'video' ? '视频' : kind === 'audio' ? '语音' : '文件';
    clean = '[' + label + '] ' + name;
  } else if (raw.includes('<')) {
    let xml = raw
      .replace(/<(?:satori-qq:)?mface\b[^>]*?\bsummary="([^"]*)"[^>]*\/?>/gi, (_, summary) => summary || '[表情]')
      .replace(/<(?:satori-qq:)?mface\b[^>]*\/?>/gi, '[表情]')
      .replace(/<(?:emoji|face)\b[^>]*\/?>/gi, '[表情]')
      .replace(/<img\b[^>]*>/gi, (tag) => (/sub[-_]type\s*=\s*["']?1/i.test(tag) ? '[动画表情]' : '[图片]'))
      .replace(/<image\b[^>]*>/gi, '[图片]')
      .replace(/<video\b[^>]*>(?:[\s\S]*?<\/video>)?/gi, '[视频]')
      .replace(/<(?:audio|record)\b[^>]*>(?:[\s\S]*?<\/(?:audio|record)>)?/gi, '[语音]')
      .replace(/<file\b[^>]*?\b(?:name|title)="([^"]*)"[^>]*\/?>/gi, (_, name) => (name ? '[文件] ' + name : '[文件]'))
      .replace(/<file\b[^>]*\/?>/gi, '[文件]')
      .replace(/<at\b[^>]*\btype="all"[^>]*\/?>/gi, '@全体成员')
      .replace(/<at\b[^>]*\bname="([^"]*)"[^>]*\/?>/gi, (_, name) => (name ? '@' + name : '@某人'))
      .replace(/<at\b[^>]*\/?>/gi, '@某人')
      .replace(/<(?:json|lightapp|ark|xml)\b[^>]*>(?:[\s\S]*?<\/(?:json|lightapp|ark|xml)>)?/gi, '[卡片消息]')
      .replace(/<message\b[^>]*\bforward\b[^>]*>/gi, '[合并转发] ')
      .replace(/<[^>]+>/g, '');
    xml = xml.replace(/&quot;/g, '"').replace(/&#39;|&apos;/g, "'").replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&').replace(/[ \t]+/g, ' ').replace(/\n{3,}/g, '\n\n').trim();
    clean = xml || raw.replace(/<[^>]+>/g, '').trim();
  } else clean = raw;
  return clean.length > 260 ? clean.slice(0, 260) + '…' : clean;
}

export function receiptReason(r) {
  const d = String(r.detail || '');
  if (/自动重试(?:时)?(?:文件已不存在|载荷损坏|缺少文件信息|路径越界|原文件为空)|自动重试前保存文件失败/.test(d)) return { key: 'retry_aborted', label: '自动重试未能完成', tone: 'warn', recheck: true, human: '首次发送遇到的只是临时问题，但宿主随后自动补发时，这次发送依赖的本地临时文件或重试数据已经不可用（例如插件在发送返回后清理了临时目录），所以没有再次发给平台，消息没有送达。', advice: '新版本宿主会在自动重试前把文件副本保存在自己的重试区，重试成功或结束后自动回收；这条旧记录可直接忽略，需要的话重新触发一次对应功能即可。' };
  if (/自动重试(?:时)?上传文件失败/.test(d)) return { key: 'retry_upload', label: '自动重试上传失败', tone: 'warn', recheck: true, human: '平台临时失败后，宿主自动补发时重新上传媒体文件没有成功，本次没有再次发给平台，消息没有送达。', advice: '展开技术详情查看上传失败原因；需要的话重新触发一次对应功能，或直接忽略这条旧记录。' };
  if (/自动重试 \d+ 次后仍未发出/.test(d)) return { key: 'retry_exhausted', label: '自动重试已用尽', tone: 'warn', recheck: true, human: '平台持续临时不可用，宿主已按期自动重试多次仍未发出，现已停止重试，消息没有送达。', advice: '等连接恢复后重新触发一次对应功能即可；这条旧记录可直接忽略。' };
  if (/session_stabilizing|kernel_offline/i.test(d)) return { key: 'stabilizing', label: '连接短暂不稳定', tone: 'warn', recheck: true, human: '发送时 QQ 连接正在稳定中或内核暂不可用，请求在交给 QQ 前被临时拒绝（503），消息没有送达。', advice: '新版本会由宿主自动等待并重试；仍看到这条说明自动重试已停止，不需要补发的话直接忽略即可。' };
  if (/媒体转存失败|outbound media|media_materialize/i.test(d)) return { key: 'media_materialize', label: '媒体转存失败', tone: 'err', recheck: false, human: '发送前宿主尝试把远端图片或文件下载并上传到目标平台账号，但没有成功，消息没有发出，也没有把必然被拒绝的远端链接交给平台。', advice: '展开技术详情查看是下载失败、地址失效还是超出平台大小限制；修正后重新触发一次对应功能即可，不需要核对。' };
  if (/media_unresolved|remote URLs cannot be fetched/i.test(d)) return { key: 'media', label: '媒体文件未上传', tone: 'err', recheck: false, human: '微信侧没有拿到要发送的图片或文件：平台只接受先上传的媒体，直接给远程链接会被拒绝，消息没有送达。', advice: '新版宿主会在发送前自动下载并上传远端媒体；这条旧记录可直接忽略，重新触发一次对应功能即可。' };
  if (/send failed \(code=-13100\)|code=-13100|mface requires|mface element|no sendable elements|invalid element/i.test(d)) return { key: 'mface', label: '内容元素被平台拒绝', tone: 'err', recheck: false, human: '发送内容里有平台不支持的元素或表情参数无效（QQ 内核明确拒收），消息确定没有送达。', advice: '新版复读机已会补齐完整表情参数并在参数缺失时降级为文字；这条旧记录可直接忽略，不需要核对。' };
  if (/send failed \(code=120\)|code=120\b/.test(d)) return { key: 'code120', label: '平台拒绝该消息', tone: 'err', recheck: false, human: 'QQ 平台明确拒绝了这次发送（常见于内容审核、引用对象或发送频率限制，不是机器人掉线），消息确定没有送达。', advice: '新版网页截图已支持去掉引用重试并在失败时发文字链接兜底；旧记录可直接忽略。' };
  if (/send failed \(code=110\)|not_in_group|被移出|不在群/i.test(d)) return { key: 'notingroup', label: '账号不在群内或无发言权限', tone: 'err', recheck: false, human: '发送时机器人账号已不在目标群或被禁言/限制发言，平台明确拒收，消息没有送达。', advice: '检查机器人是否仍在群里、是否被禁言；不需要的旧记录点忽略即可。' };
  if (/send_rejected|invalid_request|HTTP 4\d\d.*(?:mface|emoji|no sendable|void|bad_request)/i.test(d)) return { key: 'rejected', label: '内容被平台拒绝', tone: 'err', recheck: false, human: '平台明确拒收了这次发送（内容、参数或权限不合规），消息确定没有送达。', advice: '查看技术详情里的具体原因，修正后再试；旧记录可直接忽略。' };
  if (/internal resource login not found/i.test(d)) return { key: 'foreignmedia', label: '媒体句柄属于其他账号或平台', tone: 'warn', recheck: false, human: '发送时引用的图片或文件句柄不属于本次发送的账号或平台（常见于跨平台转存），目标平台无法读取它，消息里的媒体没有送达。', advice: '新版防撤回会按目标账号重新上传媒体再发送；旧记录可直接忽略，若已收到文字兜底则无需处理。' };
  if (/resource unavailable|unregistered|media_expired|media_not_found|media not found|media link expired|no download context/i.test(d)) return { key: 'stale', label: '媒体资源已失效', tone: 'warn', recheck: false, human: '发送时引用的图片或文件句柄已过期或被清理（旧句柄会 404），平台没有收到有效媒体。', advice: '新版已改为发送前新鲜上传并使用持久资源索引；旧记录可直接忽略，若已收到文字兜底则无需处理。' };
  if (/HTTP 429|rate_limit|outbound_queue|busy/i.test(d)) return { key: 'throttled', label: '平台限流或队列繁忙', tone: 'warn', recheck: true, human: '发送前触发了限流或队列繁忙（429/503），请求还没交给 QQ，消息没有送达。', advice: '新版本宿主会自动等待并重试，多次仍失败才会显示在这里；旧记录可忽略。' };
  if (/no live connection/i.test(d)) return { key: 'offline', label: '账号当时不在线', tone: 'warn', recheck: true, human: '发送时对应账号的连接不在线，消息没有发出去。', advice: '确认账号恢复在线后，如仍需要请让对应功能重新发起；不需要则忽略。' };
  if (/send outcome unknown|code=-2|send_unknown/i.test(d)) return { key: 'unconfirmed', label: '结果未确认', tone: 'warn', recheck: true, human: '发送时没有拿到 QQ 的明确回执（可能仍在处理或确认超时），消息有可能已经送达，系统只查询记录核对，不会重复发送。', advice: '点「再核对一次」重新查询（只查不发）；确认不需要就点「忽略」收起。' };
  if (/not observed yet|reconcile retry|reconcile unconfirmed/i.test(d)) return { key: 'unconfirmed', label: '历史未确认记录', tone: 'warn', recheck: true, human: '这条记录此前结果不明且自动核对期内未找到对应消息；它也有可能实际已经发出。', advice: '点「再核对一次」重新查询（只查不发）；不需要处理就点「忽略」收起。' };
  if (/HTTP 4\d\d/i.test(d)) return { key: 'rejected', label: '被平台拒绝', tone: 'err', recheck: false, human: '平台以 4xx 拒绝了这次发送（格式、权限或内容不合规），消息确定没有送达。', advice: '展开技术详情查看原因，修正后再试；不需要的旧记录可忽略。' };
  if (/HTTP 5\d\d/i.test(d)) return { key: 'server', label: '平台服务异常', tone: 'err', recheck: true, human: '平台网关返回了 5xx 异常，本次请求没有拿到明确送达凭据。', advice: '可再核对一次确认平台状态，或直接忽略这条旧记录。' };
  return { key: 'other', label: '发送失败', tone: 'err', recheck: true, human: '这次发送平台明确返回了失败，没有确认到送达。', advice: '可再核对一次确认是否已有回执，或直接忽略这条记录。' };
}

export function receiptDiagnostic(r, data) {
  const reason = receiptReason(r);
  let detail = String(r.detail || '—');
  for (const value of [r.text, r.group_id, r.channel_id, r.self_id, r.user_id]) {
    const raw = String(value || '').trim();
    if (raw) detail = detail.split(raw).join('[已隐藏]');
  }
  detail = detail.replace(/https?:\/\/[^\s"'<>]+/gi, '[链接已隐藏]').replace(/((?:authorization|cookie|token|password|secret|api[_-]?key)["']?\s*[:=]\s*).*/gi, '$1[已隐藏]').replace(/\bBearer\s+\S+/gi, 'Bearer [已隐藏]');
  return ['Acumen · 发送失败 · ' + reason.label, fmtWhen(r.created_at) + ' · ' + platformName(r.platform) + ' · ' + featureDisplayName(r.feature, data), '回执：' + r.receipt_id + ' · 已核对 ' + (r.reconcile_attempts || 0) + ' 次', reason.human, '建议：' + reason.advice, '技术详情：', detail].join('\n');
}

export function failedReasonGroups(items) {
  const map = {};
  for (const r of items || []) { const z = receiptReason(r); if (!map[z.key]) map[z.key] = { key: z.key, label: z.label, tone: z.tone, count: 0 }; map[z.key].count += 1; }
  return Object.values(map).sort((a, b) => b.count - a.count);
}
