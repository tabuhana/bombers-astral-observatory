// Opens the site without internet. MARK is another one whenever a file is, so all of them always go together.
const MARK = "0f828a54c771f0b0";
const FILES = ["/","/site/account.css","/site/account.js","/site/astral.js","/site/el.js","/site/enter.css","/site/enter.js","/site/first.js","/site/fit.js","/site/fresh.js","/site/hold.js","/site/icon-256.png","/site/icon-64.png","/site/icons.js","/site/line.css","/site/line.js","/site/look.css","/site/look.js","/site/notes.js","/site/page.css","/site/page.js","/site/photos.js","/site/play.js","/site/shades.js","/site/start.js","/site/store.js","/site/themes.js","/site/times.js","/site/voice.js"];

const CACHE = `site-${MARK}`;

self.addEventListener("install", (event) => {
	self.skipWaiting();
	event.waitUntil(caches.open(CACHE).then((cache) => cache.addAll(FILES.map((file) => new Request(file, { cache: "reload" })))));
});

self.addEventListener("activate", (event) => event.waitUntil(tidy()));

async function tidy() {
	for (const name of await caches.keys()) if (name.startsWith("site-") && name !== CACHE) await caches.delete(name);
	await self.clients.claim();
}

self.addEventListener("fetch", (event) => {
	const { request } = event;
	const { origin, pathname } = new URL(request.url);
	if (request.method !== "GET" || origin !== location.origin || !FILES.includes(pathname)) return;
	event.respondWith(caches.open(CACHE).then(async (cache) => (await cache.match(pathname)) ?? fetch(request)));
});
