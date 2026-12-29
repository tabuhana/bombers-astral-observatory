// The one page: who it is, the notes sent, and the line to write in.
import { account } from "./account.js";
import { isReached } from "./astral.js";
import { address, el, face, icon, logo } from "./el.js";
import { makeLine } from "./line.js";
import { fits, isSending, sent, takeBack, unsent } from "./notes.js";
import { isPlaying, player, stopPlaying } from "./play.js";
import { isKept } from "./store.js";
import { clock, day } from "./times.js";

const SLOW = 5000;
const SAID = 6000;
const HERE = /iPhone|Android.*Mobile/.test(navigator.userAgent) ? ["phone", "On this phone"] : ["globe", "In this browser"];
const STATES = { here: ["here", ...HERE], waiting: ["wait", "wait", "Waiting for your PC"], has: ["has", "has", "Your PC has it"] };

function gone(files) {
	const photos = files.filter(({ kind }) => kind === "photo").length;
	const isUnheard = files.some(({ kind, seconds }) => kind === "recording" && seconds === undefined);
	return [
		photos > 0 && el("span.soft.had", {}, icon("camera", 1.1), photos === 1 ? "1 photo" : `${photos} photos`),
		isUnheard && el("span.soft.had", {}, icon("mic", 1.1), "1 recording"),
	];
}

function shown(note, isOpen, press) {
	const photos = note.files.filter(({ kind, bytes }) => kind === "photo" && bytes);
	const recording = note.files.find(({ kind, seconds }) => kind === "recording" && seconds !== undefined);
	const [kind, sign, words] = STATES[note.is];
	// Of one this device has forgotten, only the words could come back.
	const canTake = note.is !== "has" && !(note.isForgotten && note.files.length);
	const where = [icon(sign, 1.05), `${words} · ${clock(note.at)}`];
	return el(
		`div.bub.mat${isOpen ? ".open" : ""}${canTake ? ".can" : ""}`,
		{ onclick: canTake ? press : () => {} },
		photos.length > 0 && el("div.pics", {}, photos.map(({ bytes }) => el("span", {}, el("img", { src: address(bytes, "image/jpeg"), alt: "Photo" })))),
		(note.is === "has" || note.isForgotten) && gone(note.files),
		recording && player(recording),
		note.words && el("div.said", {}, note.words),
		canTake ? el(`button.st.${kind}`, { "aria-expanded": String(isOpen) }, where) : el(`span.st.${kind}`, {}, where),
	);
}

// Only what changed is touched, so nothing loses its place or moves again.
function fill(box, all) {
	const stays = new Set(all);
	for (const one of [...box.children]) if (!stays.has(one)) one.remove();
	all.forEach((one, at) => box.children[at] !== one && box.insertBefore(one, box.children[at] ?? null));
}

export function openPage(me, { signOut }) {
	const history = el("div.hist", { role: "log", tabIndex: -1 });
	const top = el("div.top");
	const notSent = el("div.unsent.mat", { role: "status", hidden: true }, icon("offline", 1.1), el("span"));
	const saying = el("div.say.mat", { role: "status", hidden: true });
	const { line, words, isQuiet, close: closeLine } = makeLine({ who: me.id, say });
	const drawn = new Map();
	let drawnDays = new Map();
	let open = null;
	let isFirst = true;
	let isAtEnd = true;
	let sayingFor = 0;
	let looking = 0;

	function say(what) {
		clearTimeout(sayingFor);
		saying.textContent = what;
		saying.hidden = false;
		sayingFor = setTimeout(() => (saying.hidden = true), SAID);
	}

	async function take(note) {
		if (!fits(note)) return say("Send what's in the line first");
		stopPlaying();
		const now = await takeBack(note);
		if (now === "back") words.focus();
		if (now === "late") say("Your PC has begun to fetch it");
		if (now === "away") say("Taking it back needs internet");
	}

	function drawHistory() {
		const notes = sent();
		if (!notes.some(({ id, is }) => id === open && is !== "has")) open = null;
		const all = [];
		const days = new Map();
		let isNew = false;
		for (const note of notes) {
			const date = day(note.at);
			if (!days.has(date)) {
				days.set(date, drawnDays.get(date) ?? el("span.day.mat", {}, date));
				all.push(days.get(date));
			}
			const as = `${note.is} ${open === note.id} ${clock(note.at)} ${note.files.map(({ bytes }) => (bytes ? 1 : 0))}`;
			let one = drawn.get(note.id);
			if (one?.as !== as) {
				const made = shown(note, open === note.id, () => {
					if (!getSelection().isCollapsed) return;
					open = open === note.id ? null : note.id;
					drawHistory();
				});
				if (!one && !isFirst) {
					made.classList.add("new");
					made.addEventListener("animationend", () => made.classList.remove("new"), { once: true });
					isNew = true;
				}
				one = { as, made };
				drawn.set(note.id, one);
			}
			all.push(one.made);
			if (open === note.id) all.push(el("div.under", {}, el("button.k2.mat", { onclick: () => take(note) }, icon("undo", 1.05), "Take back")));
		}
		for (const id of drawn.keys()) if (!notes.some((note) => note.id === id)) drawn.delete(id);
		if (!notes.length) all.push(el("div.empty.mat", {}, logo(256), el("span", {}, "What you write here goes to Bombers on your PC.")));
		drawnDays = days;
		fill(history, all);
		if (isFirst || isNew || isAtEnd) history.scrollTop = history.scrollHeight;
		isFirst = false;
	}

	function drawUnsent() {
		clearTimeout(looking);
		const all = unsent();
		const refused = all.find((note) => note.why);
		const oldest = Math.min(...all.map((note) => note.at));
		const isLong = Date.now() - oldest >= SLOW;
		if (all.length && isReached() && !isLong) looking = setTimeout(drawUnsent, SLOW);
		notSent.hidden = !all.length || (isReached() && !isLong);
		const one = all.length === 1;
		const lost = isKept() ? "Open this with internet within a week" : "Close this page";
		const link = isKept() ? ", or" : " and";
		notSent.lastChild.textContent =
			isReached() && refused
				? `${one ? "Not" : `${all.length} not`} sent yet. ${refused.why}`
				: `${one ? "Not" : `${all.length} not`} sent yet. ${lost}${link} ${one ? "it is" : "they are"} lost`;
	}

	function drawTop(isOpen = false) {
		const picture = (does, label) => el("button.meky", { "aria-label": label, "aria-expanded": String(isOpen), onclick: does }, face("me", me, me.picture));
		if (isOpen) top.replaceChildren(account(me, { picture: picture(() => drawTop(false), "Close your account"), signOut }));
		else top.replaceChildren(el("div.head.mat", {}, logo(), el("span.nm", {}, "Bombers"), picture(() => drawTop(true), "Your account")));
		top.dataset.open = isOpen ? "yes" : "no";
	}

	const redraw = () => {
		drawHistory();
		drawUnsent();
	};
	const onLook = () => {
		if (!isFirst) drawHistory();
	};
	const sizes = new ResizeObserver(() => isAtEnd && (history.scrollTop = history.scrollHeight));
	history.addEventListener("scroll", () => (isAtEnd = history.scrollHeight - history.scrollTop - history.clientHeight < 80));
	addEventListener("notes", redraw);
	addEventListener("reached", drawUnsent);
	addEventListener("look", onLook);
	sizes.observe(history);
	drawTop();
	document.querySelector("main").className = "pg";
	document.querySelector("main").replaceChildren(top, notSent, history, saying, line);
	redraw();

	return {
		who(now) {
			me = now;
			if (top.dataset.open === "no") drawTop();
		},
		/// Whether nobody would notice if the page were opened anew.
		isQuiet: () => isQuiet() && !isPlaying() && !isSending() && top.dataset.open === "no",
		close() {
			closeLine();
			clearTimeout(looking);
			removeEventListener("notes", redraw);
			removeEventListener("reached", drawUnsent);
			removeEventListener("look", onLook);
			sizes.disconnect();
		},
	};
}
