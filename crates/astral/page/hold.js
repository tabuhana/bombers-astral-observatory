// How a finger or a mouse holds the key. What the iPhone really makes of it decides the numbers here, and nothing
// outside this file and voice.js has to change for it.
export const RULES = {
	/// Whether the key can be held at all. If not, a tap starts and a tap stops.
	canHold: true,
	/// So long is still a tap, in ms. A tap never asks for the microphone.
	tap: 250,
	/// So long is a slow tap if there is something to send, in ms: it sends that, and records nothing.
	slow: 1000,
	/// So far to the left throws away, so far up goes on without holding, in px.
	left: 110,
	up: 84,
	/// A recording under so many seconds is a slip.
	slip: 1,
	/// So long after "Recording" could have begun without a sound, it says so all the same, in ms.
	silent: 1500,
	/// So long after the last recording the browser still remembers its yes, in ms. Safari forgets after 10 minutes.
	yes: 9 * 60 * 1000,
};

/// `on` has tap(), hold() which says whether it holds, slide(x, y), left(), up(), let(ms) and taken().
export function holding(key, on) {
	let from = null;
	let isHeld = false;
	let since = 0;
	let timer = 0;

	function down(x, y) {
		from = [x, y];
		since = performance.now();
		isHeld = false;
		if (RULES.canHold) timer = setTimeout(() => (isHeld = on.hold()), RULES.tap);
	}

	function end() {
		clearTimeout(timer);
		const was = isHeld;
		[from, isHeld] = [null, false];
		on.slide(0, 0);
		return was;
	}

	function move(x, y) {
		if (!from || !isHeld) return;
		const [left, up] = [Math.max(0, from[0] - x), Math.max(0, from[1] - y)];
		if (left > RULES.left && left > up) {
			end();
			on.left();
		} else if (up > RULES.up && up >= left) {
			end();
			on.up();
		} else if (left > up) on.slide(-left, 0);
		else on.slide(0, -up);
	}

	function lift(x, y) {
		if (!from) return;
		const isAway = Math.hypot(x - from[0], y - from[1]) > 40;
		if (end()) on.let(performance.now() - since);
		else if (!isAway) on.tap();
	}

	function taken() {
		if (from && end()) on.taken();
	}

	// The page takes the whole touch: no magnifier, no scrolling, and the keyboard stays as it is.
	const touch = (does) => (event) => {
		event.preventDefault();
		does(event.changedTouches[0].clientX, event.changedTouches[0].clientY);
	};
	const all = { passive: false };
	key.addEventListener("touchstart", touch((x, y) => from || down(x, y)), all);
	key.addEventListener("touchmove", touch(move), all);
	key.addEventListener("touchend", touch(lift), all);
	key.addEventListener("touchcancel", taken);
	key.addEventListener("contextmenu", (event) => event.preventDefault());

	key.addEventListener("mousedown", (event) => {
		event.preventDefault();
		if (event.button === 0) down(event.clientX, event.clientY);
	});
	addEventListener("mousemove", (event) => move(event.clientX, event.clientY));
	addEventListener("mouseup", (event) => event.button === 0 && lift(event.clientX, event.clientY));
	// Something else in front ends a recording, but a tap that has begun still counts.
	addEventListener("blur", () => (isHeld ? taken() : clearTimeout(timer)));
	// A press without a finger or a mouse: VoiceOver, or a keyboard.
	key.addEventListener("click", (event) => event.detail === 0 && on.tap());
}
