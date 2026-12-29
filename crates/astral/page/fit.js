// Keeps the page in what the keyboard leaves of the screen. Safari pushes the page up to show the line, and pushes again
// if the page moves along with it. So the page only gets shorter, and Safari's push is taken back.
const KEYBOARD = 120;
const SETTLES = 150;

let from = 0;
let settling = 0;

const root = document.documentElement;
const left = () => root.clientHeight - visualViewport.height;
const isTyping = () => left() > KEYBOARD;

function move(to) {
	if (to === from) return;
	from = to;
	root.style.setProperty("--from", `${from}px`);
}

/// If Safari doesn't take it back, the page goes after it once, and never lower than the keyboard.
function settle() {
	const { offsetTop, scale } = visualViewport;
	if (scale <= 1.01) move(isTyping() ? Math.round(Math.max(0, Math.min(offsetTop, left()))) : 0);
}

function measure() {
	const { height, offsetTop, scale } = visualViewport;
	if (scale > 1.01) return;
	root.classList.toggle("typing", isTyping());
	if (isTyping()) root.style.setProperty("--high", `${Math.round(height)}px`);
	else {
		root.style.removeProperty("--high");
		move(0);
	}
	if (!from && (offsetTop > 0 || scrollY > 0)) scrollTo(0, 0);
	clearTimeout(settling);
	settling = setTimeout(settle, SETTLES);
}

function scrolls(one) {
	for (; one instanceof Element; one = one.parentElement) {
		if (one.matches("textarea")) return true;
		if (one.scrollHeight > one.clientHeight && /auto|scroll/.test(getComputedStyle(one).overflowY)) return true;
	}
	return false;
}

export function fit() {
	visualViewport.addEventListener("resize", measure);
	visualViewport.addEventListener("scroll", measure);
	// A finger beside the notes would push the page away as well.
	addEventListener("touchmove", (event) => event.cancelable && isTyping() && !scrolls(event.target) && event.preventDefault(), { passive: false });
	measure();
}
