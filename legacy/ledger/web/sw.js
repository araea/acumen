'use strict';
// Only these exact public, versioned-by-release files are allowed in CacheStorage.
const CACHE = 'sorting-ledger-shell-1';
const FILES = ['/offline.html', '/assets/app.css', '/assets/app.js', '/assets/icon.svg',
               '/assets/icon-192.png', '/assets/icon-512.png', '/manifest.webmanifest'];
self.addEventListener('install', (event) => {
  event.waitUntil(caches.open(CACHE).then((cache) => cache.addAll(FILES.map((path) =>
    new Request(path, {cache: 'reload', credentials: 'omit'})))).then(() => self.skipWaiting()));
});
self.addEventListener('activate', (event) => {
  event.waitUntil(caches.keys().then((keys) => Promise.all(keys.map((key) =>
    key.startsWith('sorting-ledger-shell-') && key !== CACHE ? caches.delete(key) : undefined)))
    .then(() => self.clients.claim()));
});
self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return;
  if (!url.search && FILES.includes(url.pathname)) {
    event.respondWith(caches.open(CACHE).then((cache) => cache.match(url.pathname)).then((saved) => saved || fetch(req)));
  } else if (req.mode === 'navigate') {
    // Network only for pages; the fallback contains no data and is always identical.
    event.respondWith(fetch(req, {cache: 'no-store'}).catch(async () => {
      const shell = await caches.open(CACHE).then((cache) => cache.match('/offline.html'));
      return shell || new Response('台账暂不可连接。', {status: 503, headers: {'Content-Type': 'text/plain; charset=utf-8', 'Cache-Control': 'no-store'}});
    }));
  }
});
