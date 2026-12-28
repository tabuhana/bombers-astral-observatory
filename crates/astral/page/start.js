import { ask, hangUp, listen, picture } from "./astral.js";
import { away, brought, enter } from "./enter.js";
import { refresh, setOwn, wearDefault, wearLast } from "./look.js";
import * as notes from "./notes.js";
import { openPage } from "./page.js";
import { clear, get, keep, put } from "./store.js";

const LONGEST = 4000;
let me = null;
let page = null;
let isAway = false;

const later = (ms) => new Promise((done) => setTimeout(done, ms));
const ready = () => (document.body.dataset.ready = "yes");

// Safari doesn't move the page above the keyboard by itself, so it is as high as what is left.
function measure() {
	const { height, offsetTop } = visualViewport;
	document.documentElement.style.setProperty("--high", `${height}px`);
	document.documentElement.style.setProperty("--from", `${offsetTop}px`);
	document.documentElement.classList.toggle("typing", innerHeight - height > 120);
}
visualViewport.addEventListener("resize", measure);
visualViewport.addEventListener("scroll", measure);
measure();

async function withPicture({ id, name, picture: called, stays }, old) {
	const bytes = old?.id === id && old.called === called ? old.picture : called && (await picture(`me/picture/${encodeURIComponent(called)}`));
	return { name: "me", id, stays, who: name, called: bytes ? called : null, picture: bytes || null };
}

const shown = ({ id, who, picture }) => ({ id, name: who, picture });

function openMine() {
	page?.close();
	page = openPage(shown(me), { signOut });
	ready();
}

async function catchUp() {
	await Promise.all([refresh(), notes.look()]);
}

function listenNow() {
	listen({ hello: catchUp, look: refresh, note: notes.heard });
}

/// Asks who is signed in: "in", "out", or "away" without an answer.
async function whoIsIn() {
	const { status, said } = await ask("GET", "me");
	if (status === 401) return "out";
	if (status !== 200) return "away";
	const isOther = me?.id !== said.id;
	if (isOther) keep(said.stays || (await notes.hasFrom(said.id)));
	me = await withPicture(said, me);
	await Promise.all([put("things", me), setOwn(said.own)]);
	if (!isOther) {
		page?.who(shown(me));
		return "in";
	}
	await notes.open(me.id);
	return "in";
}

async function signedIn(with_ = {}) {
	const now = await whoIsIn();
	if (now !== "in") return start(now, with_);
	await Promise.race([refresh(), later(LONGEST)]);
	openMine();
	listenNow();
}

function start(now, with_) {
	hangUp();
	page?.close();
	page = null;
	me = null;
	notes.close();
	keep(true);
	wearDefault();
	isAway = now === "away" && !with_.code;
	if (isAway) away();
	else enter(with_, () => signedIn());
	ready();
}

async function leave(id, what) {
	hangUp();
	page?.close();
	[page, me] = [null, null];
	notes.close();
	await clear(id, what);
	start("out", {});
}

async function signOut() {
	const { id } = me;
	// Astral tells the open line before it answers.
	hangUp();
	const { status } = await ask("POST", "sign-out");
	if (status === 204) await leave(id);
	else if (me) listenNow();
	return status === 204;
}

/// Signed out from the PC, or it ran out. Nobody was asked about what isn't sent, so that alone stays.
const signedOut = () => leave(me.id, { butUnsent: true });

async function begin() {
	const with_ = brought();
	me = (await get("things", "me")) ?? null;
	if (with_.code) return start("out", with_);
	if (me) {
		await Promise.all([wearLast(), notes.open(me.id)]);
		openMine();
		const now = await whoIsIn();
		if (now === "out") return signedOut();
		listenNow();
		return;
	}
	await signedIn(with_);
}

addEventListener("signedout", () => page && me && signedOut());
addEventListener("online", () => {
	if (me) listenNow();
	else if (isAway) signedIn();
});
document.addEventListener("visibilitychange", () => {
	if (document.hidden) hangUp();
	else if (me) listenNow();
});

if ("serviceWorker" in navigator) addEventListener("load", () => navigator.serviceWorker.register("/site/offline.js", { scope: "/" }).catch(() => {}));
begin();
