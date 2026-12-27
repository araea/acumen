/* 知微控制台 11.0.1 · 离线外壳缓存。只缓存同源版本化静态资源；页面导航、manifest 与 /api 永远走网络。 */
const VERSION = 'acumen-console-11.0.1';
const SHELL = [
  'console.css?v=11.0.1', 'workspace.js?v=11.0.1', 'app.js?v=11.0.1', 'theme.js'
];
self.addEventListener('install', (event) => {
  event.waitUntil((async () => {
    const cache = await caches.open(VERSION);
    await Promise.allSettled(SHELL.map((path) => cache.add(new Request(path, { cache: 'reload' })).catch(() => {})));
    await self.skipWaiting();
  })());
});
self.addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    const keys = await caches.keys();
    await Promise.all(keys.filter((k) => k !== VERSION).map((k) => caches.delete(k)));
    await self.clients.claim();
  })());
});
self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return;
  // manifest must stay network-fresh so installed PWA icons/theme updates are picked up.
  if (req.mode === 'navigate' || url.pathname === '/' || url.pathname === '/index.html' || url.pathname === '/manifest.webmanifest' || url.pathname.startsWith('/api/') || url.pathname === '/sw.js') return;
  if (!/\.(?:css|js|png|svg|ico|webmanifest)$/.test(url.pathname)) return;
  event.respondWith((async () => {
    const cache = await caches.open(VERSION);
    const hit = await cache.match(req);
    if (hit) return hit;
    const resp = await fetch(req);
    if (resp && resp.ok && resp.type === 'basic') { try { await cache.put(req, resp.clone()); } catch {} }
    return resp;
  })());
});
