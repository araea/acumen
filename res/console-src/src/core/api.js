/* 宿主 API 封装：令牌、超时、错误归一化、ETag 状态拉取、SSE 流。 */

const readCookie = (name) => {
  try {
    return document.cookie.split(';').map((x) => x.trim()).find((x) => x.startsWith(name + '='))?.slice(name.length + 1) || '';
  } catch (e) { return ''; }
};

let token = '';
try {
  const params = new URLSearchParams(location.search);
  const urlToken = (params.get('t') || '').trim();
  if (urlToken) {
    token = urlToken;
    try { localStorage.setItem('acumen_token', urlToken); } catch (e) {}
    try {
      params.delete('t');
      const qs = params.toString();
      history.replaceState(history.state, '', location.pathname + (qs ? '?' + qs : '') + location.hash);
    } catch (e) {}
  } else {
    token = (() => { try { return localStorage.getItem('acumen_token') || ''; } catch (e) { return ''; } })() || readCookie('acumen_token');
  }
} catch (e) {}

export const authToken = () => token;
export const withToken = (path) => path + (path.includes('?') ? '&' : '?') + 't=' + encodeURIComponent(token);

export class ApiError extends Error {
  constructor(message, status, body) { super(message); this.status = status; this.body = body; }
}

function friendly(status, text) {
  const t = String(text || '').trim();
  if (status === 401) return '未授权：请从终端重新运行 acumen console 打开控制台';
  if (t && t.length <= 200 && !/^\s*</.test(t)) return t;
  if (status === 404) return '没有找到对应内容';
  if (status === 409) return '当前状态下无法执行该操作';
  if (status >= 500) return '宿主内部错误，请稍后重试';
  return '请求失败（HTTP ' + status + '）';
}

export async function api(path, opts = {}) {
  const { method = 'GET', body, raw = false, contentType = 'application/json', timeout = 30000, headers = {}, signal } = opts;
  const url = withToken(path);
  const init = { method, headers: { Accept: 'application/json', ...headers }, credentials: 'same-origin' };
  if (method !== 'GET' && method !== 'HEAD') {
    init.headers['x-acumen-token'] = token;
    if (body !== undefined && body !== null) {
      if (raw) { init.body = body; init.headers['Content-Type'] = contentType; }
      else { init.body = typeof body === 'string' ? body : JSON.stringify(body); init.headers['Content-Type'] = 'application/json'; }
    }
  }
  if (signal) init.signal = signal;
  else if (typeof AbortController !== 'undefined') {
    const ctl = new AbortController();
    init.signal = ctl.signal;
    var timer = setTimeout(() => ctl.abort(), timeout);
  }
  let res;
  try { res = await fetch(url, init); }
  catch (e) {
    clearTimeout(timer);
    if (e && e.name === 'AbortError') throw new ApiError('请求超时，请稍后重试', 0, '');
    throw new ApiError('无法连接知微宿主，请确认服务正在运行', 0, String(e && e.message || e));
  }
  clearTimeout(timer);
  const text = await res.text();
  if (!res.ok) throw new ApiError(friendly(res.status, text), res.status, text);
  if (!text) return { ok: true };
  try { return JSON.parse(text); } catch (e) { return { ok: true, raw: text }; }
}

export const apiGet = (path, opts) => api(path, opts);
export const apiPost = (path, body, opts) => api(path, { ...opts, method: 'POST', body });

/* 带 ETag 的状态拉取：304 时不重复传输 80KB gzip 的状态快照，也避免宿主重复序列化。 */
export async function fetchState(etag) {
  const headers = { Accept: 'application/json' };
  if (etag) headers['If-None-Match'] = etag;
  let res;
  try { res = await fetch(withToken('/api/state'), { headers, credentials: 'same-origin', cache: 'no-store' }); }
  catch (e) { throw new ApiError('无法连接知微宿主，请确认服务正在运行', 0, ''); }
  if (res.status === 304) return { status: 304, etag };
  const text = await res.text();
  if (!res.ok) throw new ApiError(friendly(res.status, text), res.status, text);
  let data;
  try { data = JSON.parse(text); } catch (e) { throw new ApiError('状态数据格式异常', res.status, text); }
  return { status: 200, data, etag: res.headers.get('etag') || '' };
}

/* SSE（EventSource 不能自定义请求头，因此用 ?t=）。返回关闭函数。 */
export function openStream(path, { onReady, onData, onError } = {}) {
  let closed = false;
  let es = null;
  let retryTimer = null;
  const connect = () => {
    if (closed) return;
    try { es = new EventSource(withToken(path)); } catch (e) { onError && onError(e); return; }
    es.addEventListener('ready', (ev) => { if (!closed) onReady && onReady(ev); });
    es.onmessage = (ev) => { if (!closed) onData && onData(ev.data); };
    es.onerror = () => {
      if (closed) return;
      onError && onError();
      try { es.close(); } catch (e) {}
      if (retryTimer) clearTimeout(retryTimer);
      retryTimer = setTimeout(connect, 4000);
    };
  };
  connect();
  return () => {
    closed = true;
    if (retryTimer) clearTimeout(retryTimer);
    try { es && es.close(); } catch (e) {}
  };
}
