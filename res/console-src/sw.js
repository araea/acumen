/* 知微控制台 Service Worker：外壳静态资源缓存优先，页面导航、manifest 与 API 永远走网络。 */
const VERSION = 'acumen-console-__VERSION__';
const SHELL = ['console.css?v=__VERSION__', 'app.js?v=__VERSION__', 'theme.js?v=__VERSION__'];
const STATIC_RE = /\.(css|js|png|svg|ico|webmanifest)$/;

self.addEventListener('install', (event) => {
  event.waitUntil((async () => {
    try {
      const cache = await caches.open(VERSION);
      await Promise.all(SHELL.map(async (url) => {
        try { await cache.add(new Request(url, { cache: 'reload' })); } catch (e) {}
      }));
    } catch (e) {}
    await self.skipWaiting();
  })());
});

self.addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    try {
      const keys = await caches.keys();
      await Promise.all(keys.filter((k) => k !== VERSION).map((k) => caches.delete(k)));
    } catch (e) {}
    await self.clients.claim();
  })());
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;
  let url;
  try { url = new URL(req.url); } catch (e) { return; }
  if (url.origin !== self.location.origin) return;
  const p = url.pathname;
  if (p === '/' || p === '/index.html' || p === '/sw.js' || p === '/manifest.webmanifest' || p.indexOf('/api/') === 0) return;
  if (!STATIC_RE.test(p)) return;
  event.respondWith((async () => {
    try {
      const cache = await caches.open(VERSION);
      const hit = await cache.match(req, { ignoreSearch: true });
      if (hit) return hit;
      const resp = await fetch(req);
      if (resp && resp.ok && resp.type === 'basic') cache.put(req, resp.clone()).catch(() => {});
      return resp;
    } catch (e) { return fetch(req); }
  })());
});
