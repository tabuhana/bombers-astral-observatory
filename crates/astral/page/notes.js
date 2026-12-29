// The notes on this device, and getting them to Astral. A note is a draft in the line, then "here" (in this browser),
// "waiting" (at Astral, for the PC) or "has" (the PC has it). Its files are kept beside it until the PC has them.
import { ask, give } from "./astral.js";
import { forget } from "./el.js";
import { all, allOf, drop, dropOf, get, isKept, put, steady } from "./store.js";

const WEEK = 7 * 24 * 60 * 60 * 1000;
const AGAIN = 15000;
export const MOST = { words: 10000, photos: 5, photo: 10 * 1024 * 1024, recording: 25 * 1024 * 1024 };

let who = null;
let notes = [];
let forgotten = [];
let other = null;
/// The line holds something that isn't kept yet.
let isWritten = false;
let again = 0;

const changed = () => dispatchEvent(new Event("notes"));
const isPhoto = ({ kind }) => kind === "photo";
export const isRecording = ({ kind }) => kind === "recording";

async function read() {
	const mine = who;
	const knownOf = (id) => notes.find((note) => note.id === id);
	const whole = async (note) => {
		const old = knownOf(note.id);
		return { ...note, files: old?.files.length === note.files.length ? old.files : await withBytes(note) };
	};
	await steady(
		async () => Promise.all((await all("notes")).filter((note) => note.who === mine).map(whole)),
		(kept) => mine === who && takeIn(kept),
	);
}

function takeIn(kept) {
	const line = notes.find((note) => note.is === "draft");
	const old = kept.find((note) => note.id === line?.id);
	const words = line?.words ?? "";
	const isMine = line && (isWritten || !kept.some((note) => note.is === "draft"));
	notes = kept.map((note) => (note === old && note.is === "draft" && isMine ? line : Object.assign(notes.find(({ id }) => id === note.id) ?? {}, note)));
	if (isMine && !old) notes.push(line);
	notes.sort((one, two) => one.at - two.at);
	// Another tab sent it while more was written here.
	if (isWritten && old && old.is !== "draft" && words !== old.words) draft().words = words;
}

// What is shown is held in memory; a photo's full size stays in the store until it is sent.
async function withBytes(note) {
	const kept = new Map((await allOf("files", note.id)).map((file) => [file.n, file]));
	return note.files.map((file) => ({ ...file, bytes: isPhoto(file) ? kept.get(file.n)?.small : kept.get(file.n)?.bytes }));
}

const bare = (note) => ({ ...note, files: note.files.map(({ bytes, ...file }) => file) });

async function save(note) {
	// Signed out or gone meanwhile, it mustn't come back.
	if (!notes.includes(note)) return;
	if (note.is === "draft") isWritten = false;
	await put("notes", bare(note));
	other?.postMessage(who);
}

/// The notes of that person, from the device.
export async function open(id) {
	who = id;
	[notes, forgotten] = [[], []];
	other?.close();
	other = isKept() ? new BroadcastChannel("notes") : null;
	if (other) other.onmessage = async ({ data }) => data === who && (await read(), changed());
	await read();
	for (const note of notes) if (note.is === "has" && note.had < Date.now() - WEEK) await gone(note);
	changed();
}

export function close() {
	who = null;
	isWritten = false;
	[notes, forgotten] = [[], []];
	clearTimeout(again);
	other?.close();
	other = null;
}

export const sent = () => [...forgotten, ...notes.filter((note) => note.is !== "draft")].sort((one, two) => one.at - two.at);
export const unsent = () => notes.filter((note) => note.is === "here");

/// How many aren't sent on this device, whoever they belong to.
export const unsentHere = async () => (await all("notes")).filter((note) => note.is === "here").length;

/// Whether this device still has something of that person's from an earlier sign-in.
export const hasFrom = async (id) => (await all("notes")).some((note) => note.who === id);

export function draft() {
	let found = notes.find((note) => note.is === "draft");
	if (!found) notes.push((found = { id: crypto.randomUUID(), who, at: Date.now(), words: "", files: [], is: "draft" }));
	return found;
}

export const isEmpty = (note) => !note.words.trim() && !note.files.length;
export function write(words) {
	draft().words = words;
	isWritten = true;
}
export const saveDraft = () => (who === null ? null : save(draft()));

/// `file` is { kind, type, bytes } and, for a photo, `small` to show; for a recording `seconds` and `levels`.
export async function add({ bytes, small, ...file }) {
	const note = draft();
	isWritten = true;
	const n = Math.max(-1, ...note.files.map((one) => one.n)) + 1;
	await put("files", { note: note.id, n, bytes, small });
	note.files.push({ ...file, n, size: bytes.byteLength, bytes: small ?? bytes });
	await save(note);
	changed();
}

export async function remove(file) {
	const note = draft();
	note.files = note.files.filter((one) => one !== file);
	await drop("files", [note.id, file.n]);
	if (file.bytes) forget(file.bytes);
	await save(note);
	changed();
}

/// What is in the line goes.
export async function sendDraft() {
	const note = draft();
	if (isEmpty(note)) return;
	isWritten = false;
	Object.assign(note, { is: "here", at: Date.now(), words: note.words.trim() });
	// The line is empty at once, before the next word.
	changed();
	await save(note);
	send();
}

async function gone(note) {
	notes = notes.filter((one) => one !== note);
	await dropOf("files", note.id);
	await drop("notes", note.id);
	other?.postMessage(who);
}

let going = null;
let wanted = false;

export const isSending = () => going !== null;

/// Sends what isn't sent yet. Asked again while it does, it looks once more.
export function send() {
	wanted = true;
	going ??= (navigator.locks ? navigator.locks.request("send", sendAll) : sendAll()).finally(() => (going = null));
	return going;
}

async function sendAll() {
	clearTimeout(again);
	if (!navigator.onLine) return;
	const tried = new Set();
	while (wanted) {
		wanted = false;
		for (let note = next(tried); note; note = next(tried)) {
			tried.add(note);
			if ((await sendOne(note)) === "away") {
				again = setTimeout(() => document.hidden || send(), AGAIN);
				return;
			}
		}
	}
}

const next = (tried) => unsent().find((note) => !tried.has(note) && !note.isBack);

// What Astral calls a note's files.
function parts(note) {
	let photos = 0;
	return note.files.map((file) => ({ part: isPhoto(file) ? `photo-${++photos}` : "recording", ...file }));
}

async function sendOne(note) {
	const files = parts(note);
	if (!note.isTried) await save(Object.assign(note, { isTried: true }));
	let { status, said } = await ask("PUT", `notes/${note.id}`, { made: note.at, words: note.words, files: files.map(({ part, type, size }) => ({ part, type, size })) });
	const sent = new Set();
	while (status === 200 && said.says === "go-on") {
		const next = files.find(({ part }) => said.missing.includes(part));
		const file = next && !sent.has(next.part) && (await get("files", [note.id, next.n]));
		if (!file) return "broken";
		sent.add(next.part);
		({ status, said } = await give(`notes/${note.id}/${next.part}`, file.bytes, next.type));
	}
	if (note.is !== "here") return "changed";
	if (said.says === "taken-back") {
		await wasTaken(note);
		return "back";
	}
	if (said.says === "wrong") {
		note.why = typeof said.why === "string" ? said.why : "It can't be sent.";
		await save(note);
		changed();
		return "wrong";
	}
	if (!["waiting", "fetched"].includes(said.says)) return "away";
	await became(note, said.says === "fetched" ? "has" : "waiting");
	return "sent";
}

async function became(note, now) {
	note.is = now;
	delete note.why;
	if (now === "has") {
		note.had = Date.now();
		for (const file of note.files) {
			if (file.bytes) forget(file.bytes);
			delete file.bytes;
		}
	}
	await save(note);
	if (now === "has") await dropOf("files", note.id);
	changed();
}

/// What Astral says a note is now.
export async function heard({ id, now }) {
	const note = notes.find((one) => one.id === id);
	if (note?.is !== "waiting") return;
	if (now === "fetched") await became(note, "has");
	else if (now === "taken-back") await wasTaken(note);
	else if (now === "unknown" || now === "arriving") {
		await became(note, "here");
		send();
	}
}

const kindOf = (part) => ({ kind: part === "recording" ? "recording" : "photo" });

/// What became of what waits, and what waits that this device no longer knows of.
export async function look() {
	const waiting = notes.filter((note) => note.is === "waiting").map(({ id }) => id);
	for (let at = 0; at < waiting.length; at += 200) {
		const { status, said } = await ask("POST", "notes/now", { ids: waiting.slice(at, at + 200) });
		if (status !== 200) return;
		for (const one of said.notes) await heard(one);
	}
	const { status, said } = await ask("GET", "notes");
	if (status !== 200) return;
	forgotten = said.notes
		.filter(({ id, made }) => Number.isFinite(made) && !notes.some((note) => note.id === id))
		.map(({ id, made, words, files }) => ({ id, at: made, words: String(words ?? ""), files: (files ?? []).map(kindOf), is: "waiting", isTried: true, isForgotten: true }));
	changed();
	if (unsent().length) send();
}

/// Whether a note's things fit in the line beside what is there.
export function fits(note) {
	const line = draft();
	const both = [...line.files, ...note.files];
	return both.filter(isPhoto).length <= MOST.photos && both.filter(isRecording).length <= 1 && line.words.length + note.words.length < MOST.words;
}

// One at a time in all tabs of this browser, as each hears that a note was taken back.
let last = Promise.resolve();
const alone = (what) => (navigator.locks ? navigator.locks.request("back", what) : (last = last.then(what, what)));

async function intoLine(note) {
	const files = new Map((await allOf("files", note.id)).map((file) => [file.n, file]));
	const line = draft();
	write([note.words, line.words].filter(Boolean).join("\n"));
	for (const { bytes, n, size, ...file } of note.files) if (files.has(n)) await add({ ...file, bytes: files.get(n).bytes, small: files.get(n).small });
	await save(line);
	await gone(note);
	forgotten = forgotten.filter((one) => one !== note);
	changed();
}

/// Astral says it was taken back: in another tab, or here and the answer was lost.
const wasTaken = (note) =>
	alone(async () => {
		if (!(await get("notes", note.id))) {
			notes = notes.filter((one) => one !== note);
			return changed();
		}
		if (fits(note)) return intoLine(note);
		Object.assign(note, { is: "here", isBack: true, why: "Take it back once the line is empty." });
		await save(note);
		changed();
	});

/// Back into the line. "late" if a PC has begun to fetch it, "away" if Astral can't be asked.
export const takeBack = (note) =>
	alone(async () => {
		const { said } = note.isBack ? { said: { says: "gone" } } : await ask("DELETE", `notes/${note.id}`);
		if (said.says === "too-late") {
			look();
			return "late";
		}
		// One that was never tried is only here. Any other may be there whole, even if no answer came back.
		if (said.says !== "gone" && note.isTried) return "away";
		await intoLine(note);
		return "back";
	});
