/* 知微控制台 6.0 · 离线外壳缓存。只缓存同源静态资源；页面导航与 /api 永远走网络。 */
const VERSION = 'acumen-console-6.4.0';
const SHELL = [
  'console.css?v=6.4.0', 'workspace.js?v=6.4.0', 'app.js?v=6.4.0', 'theme.js',
  'icon.svg', 'icon-192.png', 'manifest.webmanifest'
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
  if (req.mode === 'navigate' || url.pathname === '/' || url.pathname === '/index.html' || url.pathname.startsWith('/api/') || url.pathname === '/sw.js') return;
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
