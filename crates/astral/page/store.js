// What stays on the device. With "Stay signed in" it is the browser's own database. Without, it is only this page's
// memory, so nothing of it is left on somebody else's PC.
const KEYS = { things: "name", notes: "id", files: ["note", "n"], pieces: ["id", "number"] };

let kept = true;
let opened = null;
let memory = null;

export const isKept = () => kept;

function open() {
	return new Promise((done, fail) => {
		const asked = indexedDB.open("bombers", 1);
		asked.onupgradeneeded = () => {
			for (const [name, keyPath] of Object.entries(KEYS)) asked.result.createObjectStore(name, { keyPath });
		};
		asked.onsuccess = () => {
			asked.result.onversionchange = () => asked.result.close();
			done(asked.result);
		};
		asked.onerror = () => fail(asked.error);
	});
}

async function run(store, mode, what) {
	opened ??= open();
	const all = (await opened).transaction(store, mode);
	const asked = what(all.objectStore(store));
	return new Promise((done, fail) => {
		all.oncomplete = () => done(asked.result);
		all.onabort = all.onerror = () => fail(all.error ?? asked.error);
	});
}

const changes = { count: 0, going: new Set() };
function change(store, what) {
	const done = run(store, "readwrite", what);
	// Pieces come all the time while recording, and nobody reads them all.
	if (store === "pieces") return done;
	changes.count++;
	changes.going.add(done);
	const over = () => changes.going.delete(done);
	done.then(over, over);
	return done;
}

/// What is kept, read once nothing of this page is on its way there, and again if something was written meanwhile. Otherwise
/// what was written just then would be taken for gone. `then` gets it at once, before anything else can happen.
export async function steady(read, then) {
	for (;;) {
		while (changes.going.size) await Promise.allSettled(changes.going);
		const { count } = changes;
		const what = await read();
		if (count === changes.count) return then(what);
	}
}

const named = (key) => JSON.stringify(key);
const keyOf = (store, thing) => (Array.isArray(KEYS[store]) ? KEYS[store].map((name) => thing[name]) : thing[KEYS[store]]);

export async function get(store, key) {
	return kept ? run(store, "readonly", (from) => from.get(key)) : memory[store].get(named(key));
}

export async function all(store) {
	return kept ? run(store, "readonly", (from) => from.getAll()) : [...memory[store].values()];
}

export async function put(store, thing) {
	if (kept) await change(store, (to) => to.put(thing));
	else memory[store].set(named(keyOf(store, thing)), thing);
}

export async function drop(store, key) {
	if (kept) await change(store, (from) => from.delete(key));
	else memory[store].delete(named(key));
}

/// All of one note's files, or of one recording's pieces, in their order.
export async function allOf(store, id) {
	if (kept) return run(store, "readonly", (from) => from.getAll(IDBKeyRange.bound([id, 0], [id, Infinity])));
	return [...memory[store].values()].filter((thing) => keyOf(store, thing)[0] === id);
}

export async function dropOf(store, id) {
	if (kept) return change(store, (from) => from.delete(IDBKeyRange.bound([id, 0], [id, Infinity])));
	for (const [name, thing] of memory[store]) if (keyOf(store, thing)[0] === id) memory[store].delete(name);
}

/// Whether what follows is to stay when the browser is closed.
export function keep(stay) {
	kept = stay;
	memory = stay ? null : Object.fromEntries(Object.keys(KEYS).map((name) => [name, new Map()]));
	if (stay) navigator.storage?.persist?.().catch(() => {});
}

/// All of that person's goes, or all but what isn't sent yet. What somebody else hasn't sent from this device stays.
export async function clear(who, { butUnsent = false } = {}) {
	if (!kept) return keep(true);
	localStorage.removeItem("look");
	for (const note of await all("notes")) {
		if (note.who !== who || (butUnsent && ["draft", "here"].includes(note.is))) continue;
		await dropOf("files", note.id);
		await drop("notes", note.id);
	}
	for (const { name } of await all("things")) if (!butUnsent || name !== "recording") await drop("things", name);
	if (!butUnsent) await change("pieces", (from) => from.clear());
}
