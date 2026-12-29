import { address, el, icon } from "./el.js";
import { long } from "./times.js";

let playing = null;

export const wave = (levels, kind = "span.wave") => el(kind, {}, (levels.length ? levels : Array(24).fill(0.2)).map(bar));

export function bar(level) {
	const made = el("i");
	made.style.height = `${Math.round(14 + 86 * level)}%`;
	return made;
}

/// A recording that can be played. Without its sound, as once the PC has it, it only says how long it was.
export function player({ bytes, type, seconds, levels = [] }) {
	const bars = wave(levels);
	const time = el("span.t", {}, long(seconds));
	if (!bytes) return el("div.chip", {}, el("span.pl.still", {}, icon("mic", 0.95)), bars, time);

	const key = el("button.pl", { "aria-label": "Play" }, icon("play", 0.8));
	const chip = el("div.chip", {}, key, bars, time);
	let sound = null;
	const stop = () => {
		sound.pause();
		if (playing === stop) playing = null;
		key.replaceChildren(icon("play", 0.8));
		key.setAttribute("aria-label", "Play");
	};
	key.onclick = (event) => {
		event.stopPropagation();
		if (playing === stop) return stop();
		playing?.();
		playing = stop;
		sound ??= listen(new Audio(address(bytes, type)));
		sound.play().catch(stop);
		key.replaceChildren(icon("pause", 0.8));
		key.setAttribute("aria-label", "Pause");
	};
	function listen(sound) {
		sound.ontimeupdate = () => {
			const along = sound.currentTime / seconds;
			[...bars.children].forEach((one, at, all) => one.classList.toggle("done", at / all.length < along));
			time.textContent = long(sound.currentTime || seconds);
		};
		sound.onended = () => {
			stop();
			sound.currentTime = 0;
			for (const one of bars.children) one.classList.remove("done");
			time.textContent = long(seconds);
		};
		return sound;
	}
	return chip;
}

export const stopPlaying = () => playing?.();
export const isPlaying = () => playing !== null;
