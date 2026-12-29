// Opens the site without internet. MARK is another one whenever a file is, so all of them always go together.
const MARK = "ef2e8bd59c677661";
const FILES = ["/","/site/Find-gairnipi.css","/site/Find-lgjo48x2.js","/site/Found-d4z8mfnp.css","/site/Found-e6y3x9va.js","/site/Place-bs8in8je.js","/site/Place-eql6yafq.js","/site/first.js","/site/icon-256.png","/site/icon-64.png","/site/index-abzm9tnn.js","/site/index-n197c58v.css"];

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
