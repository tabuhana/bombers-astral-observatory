// Opens the site without internet. MARK is another one whenever a file is, so all of them always go together.
const MARK = "027ed3b37b38acd3";
const FILES = ["/","/site/Find-ca1lby51.css","/site/Find-isnnkmk0.js","/site/Found-d4z8mfnp.css","/site/Found-eil67lrp.js","/site/Place-dexnyn4b.js","/site/Place-kxr1q0el.js","/site/first.js","/site/icon-256.png","/site/icon-64.png","/site/index-firf5aoj.css","/site/index-h9ayr62f.js"];

// The addresses the page reads itself, as in where.ts. At any other there is something else, such as the test page.
const PLACES = /^\/(((friends|notes|people)(\/[^/]+)?|quick|me|search)\/?)?$/;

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
	const file = request.mode === "navigate" && PLACES.test(pathname) ? "/" : pathname;
	if (FILES.includes(file)) event.respondWith(caches.open(CACHE).then(async (cache) => (await cache.match(file)) ?? fetch(request)));
	else if (/^\/site\/[\w.-]+\.(js|css|png)$/.test(file)) event.respondWith(caches.match(file).then((kept) => kept ?? fetch(request)));
});
