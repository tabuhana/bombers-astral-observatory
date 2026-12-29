// A theme's shades, worked out as happy-mask/src/theme.rs does it. Colours are [red, green, blue], each from 0 to 1.
export const rgb = (hex) => [1, 3, 5].map((at) => Number.parseInt(hex.slice(at, at + 2), 16) / 255);
export const css = (colour, shows = 1) => `rgb(${colour.map((part) => Math.round(part * 255)).join(" ")} / ${+shows.toFixed(3)})`;
export const blend = (from, to, along) => from.map((part, at) => part + (to[at] - part) * along);

const WHITE = [1, 1, 1];
const BLACK = [0, 0, 0];

function light(colour) {
	const [red, green, blue] = colour.map((part) => (part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4));
	return 0.2126 * red + 0.7152 * green + 0.0722 * blue;
}

export function contrast(one, other) {
	const [a, b] = [light(one), light(other)];
	return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

// The colour, moved as little as it takes to be that far from what it is on.
function apart(colour, on, toward, least) {
	for (let step = 0; step <= 20; step++) {
		const moved = blend(colour, toward, step / 20);
		if (contrast(moved, on) >= least) return moved;
	}
	return toward;
}

function inkOn(colour) {
	const better = (dark, bright) => (contrast(dark, colour) >= contrast(bright, colour) ? dark : bright);
	const soft = better(rgb("#19171c"), rgb("#fcfaff"));
	return contrast(soft, colour) >= 4.5 ? soft : better(BLACK, WHITE);
}

function lit(has, on) {
	const shows = contrast(has.selection, on) >= 1.15 && contrast(has.foreground, has.selection) >= 4.5;
	return shows ? has.selection : blend(on, has.foreground, 0.16);
}

// A theme that is all greys has them from light to dark, so they can still be told apart.
function hues(has) {
	const all = [has.red, has.orange, has.yellow, has.green, has.blue, has.magenta];
	const isGrey = (colour) => Math.max(...colour) - Math.min(...colour) < 0.06;
	return all.every(isGrey) ? [0.95, 0.35, 0.2, 0.4, 0.6, 0.78].map((along) => blend(has.background, has.foreground, along)) : all;
}

/// Each shade as [colour, how much it shows].
export function shades({ colours, items }) {
	const has = Object.fromEntries(Object.entries(colours).map(([name, hex]) => [name, rgb(hex)]));
	const flat = items === "terminal";
	const item = flat ? has.background : apart(has.lighter_background, has.background, has.foreground, 1.1);
	const on = lit(has, item);
	const accent = apart(has.accent, item, has.foreground, 2.6);
	const [, , yellow, green, blue, magenta] = hues(has);
	return {
		plate: [has.background, 1],
		item: [item, 1],
		ink: [has.foreground, 1],
		ink_soft: [apart(has.dark_foreground, item, has.foreground, 4.5), 1],
		well: items === "glass" ? [has.foreground, 0.07] : [blend(item, on, 0.42), 1],
		edge: flat ? [apart(has.muted, item, has.foreground, 1.7), 1] : [has.foreground, 0.16],
		accent: [accent, 1],
		on_accent: [inkOn(accent), 1],
		red: [has.red, 1],
		on_red: [inkOn(has.red), 1],
		yellow: [yellow, 1],
		green: [green, 1],
		blue: [blue, 1],
		magenta: [magenta, 1],
	};
}

// The theme's own ground, when there is no wallpaper: how much of its colours is washed in, as in page.css.
export const washed = (light) => (light ? { accent: 0.3, magenta: 0.22, green: 0.16 } : { accent: 0.46, magenta: 0.34, green: 0.22 });

/// How much of the theme's own colour glass needs, so that words can be read on it whatever lies behind, and the softer
/// words moved as little as it takes for the same.
export function glazed({ ink, ink_soft, plate }, behind, glass) {
	const on = (share) => behind.map((under) => blend(under, plate[0], share));
	const least = Math.min(5.5, contrast(ink[0], plate[0]) * 0.94);
	let share = 1 - 0.48 * glass;
	while (share < 1 && !on(share).every((ground) => contrast(ink[0], ground) >= least)) share = Math.min(1, share + 0.03);
	return { share, soft: on(share).reduce((soft, ground) => apart(soft, ground, ink[0], 4.5), ink_soft[0]) };
}
