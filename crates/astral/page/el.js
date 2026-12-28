import { ICONS } from "./icons.js";

/// el("button.mat.key", { onclick, "aria-label": "Send" }, "words", another)
export function el(kind, what = {}, ...inside) {
	const [tag, ...classes] = kind.split(".");
	const made = document.createElement(tag || "div");
	if (classes.length) made.className = classes.join(" ");
	if (tag === "button") made.type = "button";
	for (const [name, value] of Object.entries(what)) {
		if (name.startsWith("on")) made.addEventListener(name.slice(2), value);
		else if (name.includes("-") || name === "role") made.setAttribute(name, value);
		else made[name] = value;
	}
	made.append(...inside.flat().filter((one) => one !== null && one !== undefined && one !== false));
	return made;
}

export function icon(name, size = 1, thick = 1.8) {
	const from = document.createElement("template");
	from.innerHTML = `<svg class="ic" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${thick}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name]}</svg>`;
	const made = from.content.firstChild;
	made.style.width = made.style.height = `${size}em`;
	return made;
}

export const logo = (size = 64) => el("img.logo", { src: `/site/icon-${size}.png`, alt: "" });

/// A person's picture, or the first letter of their name.
export function face(kind, person, bytes) {
	if (!bytes) return el(`span.face.${kind}`, {}, [...(person.name || "?")][0].toUpperCase());
	return el(`span.face.${kind}`, {}, el("img", { src: address(bytes, "image/jpeg"), alt: "" }));
}

const addresses = new WeakMap();

/// Where the page finds bytes it holds itself. The same bytes have the same one.
export function address(bytes, type) {
	if (!addresses.has(bytes)) addresses.set(bytes, URL.createObjectURL(new Blob([bytes], { type })));
	return addresses.get(bytes);
}

export function forget(bytes) {
	if (!addresses.has(bytes)) return;
	URL.revokeObjectURL(addresses.get(bytes));
	addresses.delete(bytes);
}
