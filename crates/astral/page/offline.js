// Opens the site without internet. MARK is another one whenever a file is, so all of them always go together.
const MARK = "c008642c461f3ff4";
const FILES = ["/","/site/Find-g0z5s5ef.js","/site/Find-gairnipi.css","/site/Found-b5v5y8rg.js","/site/Found-d4z8mfnp.css","/site/Place-cd4l3bg7.js","/site/Place-e2x3sr25.js","/site/first.js","/site/icon-256.png","/site/icon-64.png","/site/index-ghah3tqm.js","/site/index-hl9q8uc2.css"];

const CACHE = `site-${MARK}`;

self.addEventListener("install", (event) => {
	self.skipWaiting();
	event.waitUntil(caches.open(CACHE).then((cache) => cache.addAll(FILES.map((file) => new Request(file, { cache: "reload" })))));
});

self.addEventListener("activate", (event) => event.waitUntil(tidy()));

async function tidy() {
	// The version before stays: a page that was just being opened still asks for its files.
	const old = (await caches.keys()).filter((name) => name.startsWith("site-") && name !== CACHE);
	for (const name of old.slice(0, -1)) await caches.delete(name);
	await self.clients.claim();
}

self.addEventListener("fetch", (event) => {
	const { request } = event;
	const { origin, pathname } = new URL(request.url);
	if (request.method !== "GET" || origin !== location.origin) return;
	// Every address of ours is the one page. What Astral answers itself, such as signing in, is under /site/.
	const file = request.mode === "navigate" && !pathname.startsWith("/site/") ? "/" : pathname;
	if (FILES.includes(file)) event.respondWith(caches.open(CACHE).then(async (cache) => (await cache.match(file)) ?? fetch(request)));
	else if (/^\/site\/[\w.-]+\.(js|css|png)$/.test(file)) event.respondWith(caches.match(file).then((kept) => kept ?? fetch(request)));
});
