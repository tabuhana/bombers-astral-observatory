// The line to write in: words, photos and a recording, with one key after it that sends, or records.
import { address, el, icon } from "./el.js";
import { RULES, holding } from "./hold.js";
import { MOST, add, draft, isEmpty, isRecording, remove, saveDraft, sendDraft } from "./notes.js";
import { photo } from "./photos.js";
import { bar, player, stopPlaying } from "./play.js";
import { long } from "./times.js";
import { begin, done, free, hear, letGo, release, rescued, stop, taken, throwAway, voice } from "./voice.js";

const LINES = 6;
const LIVE = 24;
const SAVE = 300;
const withKeyboard = matchMedia("(hover: hover) and (pointer: fine)");

export function makeLine({ who, say }) {
	const words = el("textarea.words", { placeholder: "A note", rows: 1, maxLength: MOST.words, "aria-label": "A note" });
	const twin = el("div.words.twin", { "aria-hidden": "true" });
	const photos = el("div.att");
	const kept = el("div.kept");
	const time = el("span.t");
	const live = el("span.wave.live");
	const slide = el("span.slide", {}, icon("left", 0.95), "Throw away");
	const stopKey = el("button.stopk", { "aria-label": "Stop", onclick: keep }, el("i"));
	const rec = el("div.rec", { role: "status" }, el("span.d"), time, live, slide, stopKey);
	const field = el("div.field.mat", {}, photos, kept, words, twin, rec);
	const chooser = el("input", { type: "file", accept: "image/*", multiple: true, onchange: chosen, "aria-label": "Photos", tabIndex: -1 });
	const camera = el("button.rk.mat.camera", { "aria-label": "Add a photo", onclick: () => chooser.click() }, icon("camera", 1.35));
	const bin = el("button.rk.mat.bin", { "aria-label": "Throw away", onclick: throwAway }, icon("trash", 1.3));
	const key = el("button.rk.acc.key", {}, icon("mic", 1.3), icon("send", 1.3, 2.4));
	const lock = el("span.lockup.mat", { "aria-hidden": "true" }, icon("lock", 1.15), icon("up", 1.05));
	const line = el("div.comp", {}, bin, camera, chooser, field, key, lock);
	let saving = 0;

	// Its twin is measured, unseen. Made small to be measured itself, the line would jump under Safari's cursor.
	function grow() {
		twin.textContent = `${words.value}\u200b`;
		const high = Math.ceil(twin.getBoundingClientRect().height);
		if (!high) return;
		const most = Math.round(Number.parseFloat(getComputedStyle(twin).lineHeight) * LINES);
		const now = `${Math.min(high, most)}px`;
		if (words.style.height !== now) words.style.height = now;
		words.classList.toggle("long", high > most);
	}

	function draw() {
		const { how, isHeld } = voice;
		const isOn = how !== "off";
		const note = draft();
		const sends = !isEmpty(note) || (isOn && !isHeld);
		Object.assign(line.dataset, { how, held: isOn && isHeld ? "yes" : "no", sends: sends ? "yes" : "no", empty: isEmpty(note) ? "yes" : "no" });
		if (how === "asking" || how === "moment") time.textContent = "One moment";
		key.setAttribute("aria-label", sends ? "Send" : "Record");
		words.readOnly = isOn;
	}

	function drawKept() {
		const note = draft();
		if (words.value !== note.words) words.value = note.words;
		photos.replaceChildren(
			...note.files
				.filter((file) => file.kind === "photo")
				.map((file) => el("span", {}, el("img", { src: address(file.bytes, "image/jpeg"), alt: "Photo" }), el("button.x", { "aria-label": "Remove the photo", onclick: () => remove(file) }, icon("x", 0.75)))),
		);
		const recording = note.files.find(isRecording);
		kept.replaceChildren(
			...(recording
				? [
						el("div.row", {}, player(recording), el("button.x.off", { "aria-label": "Remove the recording", onclick: () => (stopPlaying(), remove(recording)) }, icon("x", 0.85))),
						recording.cut !== undefined && el("span.cut", {}, icon("wait", 1), `It stopped after ${long(recording.cut)}`),
					].filter(Boolean)
				: []),
		);
		grow();
		draw();
	}

	async function saveNow() {
		clearTimeout(saving);
		saving = 0;
		await saveDraft();
	}

	async function takeIn(files) {
		const room = MOST.photos - draft().files.filter((file) => file.kind === "photo").length;
		if (files.length > room) say(`Up to ${MOST.photos} photos in one note`);
		for (const file of [...files].slice(0, room)) {
			try {
				await add(await photo(file));
			} catch {
				say("That photo can't be read");
			}
		}
	}

	async function chosen() {
		const files = [...chooser.files];
		chooser.value = "";
		await takeIn(files);
	}

	async function intoLine(file) {
		if (!file) return;
		if (draft().files.some(isRecording)) return;
		await add(file);
		await letGo();
	}

	async function keep() {
		await intoLine(await stop());
		done();
	}

	let isSending = false;
	async function send() {
		if (isSending) return;
		isSending = true;
		try {
			const wasOn = voice.how !== "off";
			if (wasOn) await intoLine(await stop());
			stopPlaying();
			await saveNow();
			await sendDraft();
			if (wasOn) done();
		} finally {
			isSending = false;
		}
	}

	function tap() {
		if (voice.how === "asking" || voice.how === "moment") return;
		if (voice.how === "free" || !isEmpty(draft())) send();
		else begin(false, who);
	}

	holding(key, {
		tap,
		hold() {
			if (voice.how !== "off" || draft().files.some(isRecording)) return false;
			stopPlaying();
			begin(true, who);
			return true;
		},
		slide(x, y) {
			line.classList.toggle("sliding", x !== 0 || y !== 0);
			line.style.setProperty("--x", `${x}px`);
			line.style.setProperty("--y", `${y}px`);
		},
		left: throwAway,
		up: free,
		async let(ms) {
			if (ms < RULES.slow && !isEmpty(draft())) await throwAway();
			// A slip leaves nothing of the recording, but what else is there still goes.
			if (release() || (voice.how === "off" && !isEmpty(draft()))) send();
		},
		taken,
	});

	hear({
		changed() {
			if (voice.how === "asking") live.replaceChildren();
			draw();
		},
		tick() {
			time.textContent = long(voice.seconds);
			live.append(bar(voice.levels.at(-1)));
			while (live.children.length > LIVE) live.firstChild.remove();
		},
		cut: intoLine,
		refused: () => say("The microphone isn't allowed here. The browser's settings for this page can change that"),
	});

	words.addEventListener("input", () => {
		draft().words = words.value;
		clearTimeout(saving);
		saving = setTimeout(saveNow, SAVE);
		grow();
		draw();
	});
	words.addEventListener("keydown", (event) => {
		if (event.key !== "Enter" || event.shiftKey || event.isComposing || !withKeyboard.matches) return;
		event.preventDefault();
		if (voice.how === "off" && !isEmpty(draft())) send();
	});
	words.addEventListener("paste", (event) => {
		const files = [...event.clipboardData.files].filter(({ type }) => type.startsWith("image/"));
		if (!files.length) return;
		event.preventDefault();
		takeIn(files);
	});

	const onKey = (event) => {
		if (voice.how === "off") return;
		if (event.key === "Escape") throwAway();
		else if (event.key === "Enter" && event.target === words && voice.how === "free") send();
	};
	const onHide = () => saving && saveNow();
	addEventListener("keydown", onKey);
	addEventListener("pagehide", onHide);
	addEventListener("resize", grow);
	addEventListener("notes", drawKept);

	rescued(who).then(intoLine);
	draw();
	requestAnimationFrame(drawKept);
	return {
		line,
		words,
		close() {
			throwAway();
			stopPlaying();
			removeEventListener("keydown", onKey);
			removeEventListener("pagehide", onHide);
			removeEventListener("resize", grow);
			removeEventListener("notes", drawKept);
		},
	};
}
