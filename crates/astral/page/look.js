// What the page wears: which theme, and putting it on.
import { ask, picture } from "./astral.js";
import { address, forget } from "./el.js";
import { blend, css, glazed, shades, washed } from "./shades.js";
import { drop, get, isKept, put } from "./store.js";
import { THEMES } from "./themes.js";

const NAMES = Object.keys(THEMES["happy-mask"].colours);
const DEFAULT = {
	...THEMES["happy-mask"],
	items: "solid",
	glass: 0,
	frost: 0,
	corners: 12,
	border: 1,
	font: "plain",
	hours: "12",
	dates: "month",
	week: "monday",
	language: "en-US",
};
const WORDS = {
	items: ["solid", "glass", "terminal"],
	font: ["plain", "mono"],
	hours: ["12", "24"],
	dates: ["day", "month", "year"],
	week: ["monday", "sunday", "saturday"],
};
const NUMBERS = { glass: 100, frost: 100, corners: 20, border: 4 };
const OWN = /^own-([a-z0-9]{16})$/;

let worn = null;
let own = null;
let wears = "";
let wall = null;
let list = [];
const had = new Map();
export let look = DEFAULT;

function isLanguage(said) {
	try {
		return typeof said === "string" && Intl.getCanonicalLocales(said).length === 1;
	} catch {
		return false;
	}
}

/// Only what is what it should be. The rest stays as it is in `else_`.
export function checked(said, else_ = DEFAULT) {
	if (said === null || typeof said !== "object" || said.shape !== 1) return else_;
	const made = { ...else_ };
	if (typeof said.light === "boolean") made.light = said.light;
	if (typeof said.name === "string") made.name = said.name;
	const colours = said.colours ?? {};
	if (/^#[0-9a-f]{6}$/i.test(colours.background) && /^#[0-9a-f]{6}$/i.test(colours.foreground)) {
		const ofIts = (name) => (/^#[0-9a-f]{6}$/i.test(colours[name]) ? colours[name] : colours[/background/.test(name) ? "background" : "foreground"]);
		made.colours = Object.fromEntries(NAMES.map((name) => [name, ofIts(name)]));
	}
	for (const [name, words] of Object.entries(WORDS)) if (words.includes(said[name])) made[name] = said[name];
	for (const [name, most] of Object.entries(NUMBERS)) if (Number.isFinite(said[name])) made[name] = Math.min(Math.max(said[name], 0), most);
	if (isLanguage(said.language)) made.language = said.language;
	return made;
}

/// "" follows what is worn everywhere.
export const wearing = () => wears;
const isOwn = () => own && wears === `own-${own.key}`;

function chosen() {
	const everywhere = checked(worn?.words);
	if (Object.hasOwn(THEMES, wears)) return checked(THEMES[wears], everywhere);
	return isOwn() ? checked(own.words, everywhere) : everywhere;
}

const isWide = () => innerWidth > innerHeight && innerWidth * devicePixelRatio > 2560;

function wallWanted() {
	const from = isOwn() ? own.wallpaper : wears ? null : worn?.wallpaper;
	const mark = from?.says === "there" ? from[isWide() ? "large" : "small"] : null;
	return /^[\w-]{1,128}$/.test(mark ?? "") ? mark : null;
}

// The darkest and the lightest of it, once blurred.
async function extremes(bytes) {
	const small = document.createElement("canvas");
	[small.width, small.height] = [12, 12];
	const drawn = small.getContext("2d", { willReadFrequently: true });
	const image = await createImageBitmap(new Blob([bytes], { type: "image/jpeg" }));
	drawn.imageSmoothingQuality = "high";
	drawn.drawImage(image, 0, 0, 12, 12);
	image.close();
	const { data } = drawn.getImageData(0, 0, 12, 12);
	const all = [];
	for (let at = 0; at < data.length; at += 4) all.push([data[at] / 255, data[at + 1] / 255, data[at + 2] / 255]);
	const bright = ([red, green, blue]) => 0.21 * red + 0.72 * green + 0.07 * blue;
	all.sort((one, other) => bright(one) - bright(other));
	return [all[0], all.at(-1)];
}

function dress(now, picture) {
	const root = document.documentElement;
	const all = shades(now);
	const { plate, accent, magenta, green } = all;
	const wash = washed(now.light);
	const behind = picture?.behind ?? [plate[0], blend(plate[0], accent[0], wash.accent), blend(plate[0], magenta[0], wash.magenta), blend(plate[0], green[0], wash.green)];
	const glass = glazed(all, behind, now.glass / 100);
	if (now.items === "glass") all.ink_soft = [glass.soft, 1];
	const vars = Object.fromEntries(Object.entries(all).map(([name, [colour, shows]]) => [`--${name.replace("_", "-")}`, css(colour, shows)]));
	vars["--corners"] = `${now.corners}px`;
	vars["--border"] = `${now.border}px`;
	vars["--held"] = `${Math.round(glass.share * 100)}%`;
	vars["--blur"] = `${Math.round(13 + now.frost * 0.09)}px`;
	const says = { made: now.items, mode: now.light ? "light" : "dark", font: now.font, wall: picture ? "yes" : "none" };

	for (const [name, value] of Object.entries(vars)) root.style.setProperty(name, value);
	Object.assign(root.dataset, says);
	document.querySelector("meta[name=theme-color]").content = now.colours.background;
	const image = document.querySelector(".ground img");
	image.hidden = !picture;
	if (picture) image.src = address(picture.bytes, "image/jpeg");
	else image.removeAttribute("src");
	if (isKept()) localStorage.setItem("look", JSON.stringify({ vars, says, plate: now.colours.background }));
	look = now;
	dispatchEvent(new Event("look"));
}

export function wearDefault() {
	had.clear();
	[worn, own, wall, wears, list] = [null, null, null, "", []];
	dress(DEFAULT, null);
}

/// What was worn last, which the browser kept.
export async function wearLast() {
	[worn, own, wall, wears] = await Promise.all([get("things", "worn"), get("things", "own"), get("things", "wall"), get("things", "wears").then((one) => one?.is ?? "")]);
	dress(chosen(), wall?.mark === wallWanted() ? wall : null);
}

async function fetchWall(mark) {
	const bytes = await picture(`wallpapers/${mark}`);
	return bytes && { name: "wall", mark, bytes, behind: await extremes(bytes) };
}

/// The device's own word, as Astral has it. One picked here that Astral hasn't heard of yet counts more.
export async function setOwn(word) {
	const mine = await get("things", "wears");
	if (mine?.unsaid) return;
	wears = Object.hasOwn(THEMES, word) || OWN.test(word) ? word : "";
	await put("things", { name: "wears", is: wears });
}

async function sayOwn() {
	const mine = await get("things", "wears");
	if (!mine?.unsaid) return;
	const { status } = await ask("POST", "me/own", { own: mine.is });
	if (status === 204 && wears === mine.is) await put("things", { name: "wears", is: wears });
}

/// Null if it is gone, undefined if it can't be had now.
async function getOwn(key) {
	const listed = list.find((one) => one.key === key);
	if (!listed) return null;
	const kept = own?.key === key ? own : undefined;
	if (kept?.mark === listed.mark) return kept;
	const { status, said } = await ask("GET", `themes/${key}`);
	if (status === 404) return null;
	return status === 200 ? { name: "own", key, ...said } : kept;
}

/// Asks Astral what is worn, and puts it on in one go. Offline, everything stays as it is.
export async function refresh() {
	await sayOwn();
	for (let times = 0; times < 3; times++) {
		const { status, said } = await ask("GET", "look");
		if (status !== 200) return;
		worn = { name: "worn", ...said.worn };
		list = (Array.isArray(said.themes) ? said.themes : []).filter(({ key, name }) => /^[a-z0-9]{16}$/.test(key) && typeof name === "string");
		const key = wears.match(OWN)?.[1];
		const isMine = key ? await getOwn(key) : undefined;
		if (isMine === null) wears = "";
		own = isMine || null;

		const mark = wallWanted();
		const fresh = mark && wall?.mark !== mark ? await fetchWall(mark) : wall;
		if (mark && fresh === null) continue;
		await wearNow(mark ? fresh : null);
		return;
	}
	await wearNow(null);
}

async function wearNow(picture) {
	if (wall && wall !== picture) forget(wall.bytes);
	wall = picture;
	dress(chosen(), wall);
	await Promise.all([
		put("things", worn),
		get("things", "wears").then((mine) => mine?.is === wears || put("things", { name: "wears", is: wears })),
		own ? put("things", own) : drop("things", "own"),
		wall ? put("things", wall) : drop("things", "wall"),
	]);
}

/// "" for the same as everywhere. `theme` is one of the person's own, as the list already has it.
export async function choose(word, theme = null) {
	wears = word;
	if (theme) own = { name: "own", ...theme };
	dress(chosen(), wall && wall.mark === wallWanted() ? wall : null);
	if (theme) await put("things", own);
	await put("things", { name: "wears", is: word, unsaid: true });
	await refresh();
}

/// The person's own themes, each as soon as it is there. Then the keys of all there are.
export async function ownThemes(each) {
	const now = [...list];
	const left = [...now];
	const next = async () => {
		for (let one = left.shift(); one; one = left.shift()) {
			const { key, name, mark } = one;
			if (had.get(key)?.as !== `${mark} ${name}`) {
				const { status, said } = await ask("GET", `themes/${key}`);
				if (status === 200) had.set(key, { as: `${mark} ${name}`, theme: { key, ...said, words: { ...said.words, name } } });
			}
			if (had.has(key)) each(had.get(key).theme);
		}
	};
	await Promise.all([next(), next(), next(), next()]);
	return now.map(({ key }) => key);
}
