// Recording. `voice.how` is what the line shows:
//   off      nothing
//   asking   the browser may be asking for the microphone
//   moment   the microphone is on, and no sound has come yet
//   held     recording while the key is held
//   free     recording without holding
import { RULES } from "./hold.js";
import { MOST } from "./notes.js";
import { allOf, drop, dropOf, get, put } from "./store.js";

const KINDS = ["audio/mp4", "audio/webm"];
const PIECE = 1000;
const TICK = 80;
const BARS = 40;

export const voice = { how: "off", isHeld: false, seconds: 0, levels: [] };
let now = null;
let lastYes = -Infinity;

/// `on` has changed(), tick(), cut(file, seconds) when it stopped by itself, and refused().
let on = null;
export const hear = (what) => (on = what);

function show(how) {
	Object.assign(voice, { how, isHeld: now?.isHeld ?? false });
	on.changed();
}

async function isAsked() {
	if (Date.now() - lastYes < RULES.yes) return false;
	try {
		return (await navigator.permissions.query({ name: "microphone" })).state !== "granted";
	} catch {
		return true;
	}
}

/// Begins, held or not. `who` is whose it is, if the page is closed in the middle.
export async function begin(isHeld, who) {
	if (now || voice.how !== "off") return;
	const mine = (now = { isHeld, isLet: false, sound: null });
	Object.assign(voice, { seconds: 0, levels: [] });
	show("asking");
	try {
		mine.asked = await isAsked();
		mine.sound = await navigator.mediaDevices.getUserMedia({ audio: true });
	} catch {
		if (now !== mine) return;
		now = null;
		show("off");
		on.refused();
		return;
	}
	lastYes = Date.now();
	if (now !== mine) return quiet(mine);
	if (mine.isLet && !mine.asked) return throwAway();
	// The question takes the finger away. After a yes it goes on without holding.
	if (mine.isLet) mine.isHeld = false;
	show("moment");
	try {
		await record(mine, who);
	} catch {
		quiet(mine);
		if (now !== mine) return;
		now = null;
		show("off");
		on.refused();
	}
}

async function record(mine, who) {
	const type = KINDS.find((kind) => MediaRecorder.isTypeSupported(kind));
	mine.id = crypto.randomUUID();
	mine.recorder = new MediaRecorder(mine.sound, { mimeType: type, audioBitsPerSecond: 64000 });
	mine.type = mine.recorder.mimeType.split(";")[0];
	mine.size = 0;
	mine.saved = put("things", { name: "recording", id: mine.id, type: mine.type, who });
	let number = 0;
	mine.recorder.ondataavailable = ({ data }) => {
		const mineNow = number++;
		mine.size += data.size;
		mine.saved = mine.saved.then(async () => data.size && put("pieces", { id: mine.id, number: mineNow, bytes: await data.arrayBuffer() }));
		if (mine.size > MOST.recording - 500_000) cut(mine);
	};
	mine.stopped = new Promise((done) => (mine.recorder.onstop = done));
	mine.recorder.onerror = () => cut(mine);
	const track = mine.sound.getAudioTracks()[0];
	track.onended = track.onmute = () => cut(mine);
	navigator.wakeLock?.request("screen").then(
		(awake) => (now === mine ? (mine.awake = awake) : awake.release()),
		() => {},
	);
	mine.level = levelOf(mine);
	mine.recorder.start(PIECE);
	mine.since = performance.now();
	mine.timer = setInterval(() => tick(mine), TICK);
}

function levelOf(mine) {
	try {
		mine.ears = new AudioContext();
		mine.ears.resume().catch(() => {});
		const listener = mine.ears.createAnalyser();
		listener.fftSize = 1024;
		mine.ears.createMediaStreamSource(mine.sound).connect(listener);
		const wave = new Float32Array(listener.fftSize);
		return () => {
			listener.getFloatTimeDomainData(wave);
			return Math.sqrt(wave.reduce((all, one) => all + one * one, 0) / wave.length);
		};
	} catch {
		return () => 0;
	}
}

function tick(mine) {
	const level = mine.level();
	if (voice.how === "moment") {
		if (level === 0 && performance.now() - mine.since < RULES.silent) return;
		mine.began = performance.now();
		show(mine.isHeld ? "held" : "free");
	}
	voice.seconds = (performance.now() - mine.began) / 1000;
	voice.levels.push(Math.min(1, level * 5));
	on.tick();
}

function quiet(mine) {
	clearInterval(mine.timer);
	for (const track of mine.sound?.getTracks() ?? []) {
		track.onended = track.onmute = null;
		track.stop();
	}
	if (mine.sound) lastYes = Date.now();
	mine.ears?.close().catch(() => {});
	mine.awake?.release().catch(() => {});
}

// The recording so far as a file, or null if there is nothing in it.
async function finish(mine) {
	const { seconds, levels } = voice;
	now = null;
	if (mine.recorder?.state !== "inactive") mine.recorder?.stop();
	await mine.stopped;
	quiet(mine);
	await mine.saved;
	return joined(mine.id, mine.type, { seconds, levels: bars(levels) });
}

async function joined(id, type, more) {
	const pieces = await allOf("pieces", id);
	const bytes = pieces.length ? await new Blob(pieces.map((piece) => piece.bytes)).arrayBuffer() : null;
	return bytes && { kind: "recording", type, bytes, ...more };
}

/// The recording is safe somewhere else, or thrown away.
export async function letGo() {
	const kept = await get("things", "recording");
	if (!kept) return;
	await dropOf("pieces", kept.id);
	await drop("things", "recording");
}

/// The finger is gone from the key: true if that sends it.
export function release() {
	if (!now) return false;
	if (voice.how === "asking") {
		now.isLet = true;
		return false;
	}
	if (voice.how === "moment" || voice.seconds < RULES.slip) {
		throwAway();
		return false;
	}
	return true;
}

/// Something took the finger away, not the person: never sent, never lost.
export function taken() {
	if (!now) return;
	if (voice.how === "asking") now.isLet = true;
	else if (voice.how === "moment") throwAway();
	else cut(now);
}

export function free() {
	if (!now) return;
	now.isHeld = false;
	show(voice.how === "held" ? "free" : voice.how);
}

export async function throwAway() {
	const mine = now;
	if (!mine) return;
	now = null;
	if (mine.recorder && mine.recorder.state !== "inactive") mine.recorder.stop();
	quiet(mine);
	show("off");
	// The last piece comes after the end.
	await mine.stopped;
	await mine.saved;
	await letGo();
}

/// Stops, and gives the file. The line goes on showing the recording until it is told `done`.
export async function stop() {
	const mine = now;
	if (!mine?.recorder || voice.how === "moment") {
		await throwAway();
		return null;
	}
	return finish(mine);
}

export const done = () => show("off");

async function cut(mine) {
	if (now !== mine) return;
	if (!mine.began) return throwAway();
	const { seconds } = voice;
	const file = await finish(mine);
	await on.cut(file && { ...file, cut: seconds });
	show("off");
}

function bars(levels) {
	const all = Math.min(BARS, levels.length);
	return Array.from({ length: all }, (_, at) => {
		const some = levels.slice(Math.floor((at * levels.length) / all), Math.floor(((at + 1) * levels.length) / all));
		return +Math.max(...some).toFixed(2);
	});
}

/// One that was going when the page was closed.
export async function rescued(who) {
	const kept = await get("things", "recording");
	if (!kept || kept.who !== who || now) return null;
	const file = await joined(kept.id, kept.type, { levels: [] });
	if (!file) {
		await letGo();
		return null;
	}
	const seconds = (await lengthOf(file)) ?? (await allOf("pieces", kept.id)).length;
	return { ...file, seconds, cut: seconds };
}

export function lengthOf({ bytes, type }) {
	return new Promise((done) => {
		const player = new Audio();
		const from = URL.createObjectURL(new Blob([bytes], { type }));
		const say = (seconds) => {
			URL.revokeObjectURL(from);
			done(Number.isFinite(seconds) && seconds > 0 ? seconds : null);
		};
		player.onloadedmetadata = () => say(player.duration);
		player.onerror = () => say(null);
		setTimeout(() => say(null), 3000);
		player.preload = "metadata";
		player.src = from;
	});
}
