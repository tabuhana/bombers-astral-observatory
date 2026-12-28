// Your account, in place of the bar at the top: who it is, the theme, and signing out.
import { el, face, icon, logo } from "./el.js";
import { checked, choose, ownThemes, wearing } from "./look.js";
import { unsent } from "./notes.js";
import { THEMES } from "./themes.js";

function card(words, isOn, press) {
	const { name, colours } = checked(words);
	const dots = ["accent", "green", "red"].map((which) => {
		const dot = el("b");
		dot.style.background = colours[which];
		return dot;
	});
	const made = el("button.th", { "aria-pressed": String(isOn), onclick: press }, name, el("i", {}, dots));
	made.style.background = colours.background;
	made.style.color = colours.foreground;
	return made;
}

function themes() {
	const box = el("div.themes");
	const list = el("div.thm");
	const yours = el("span.yours", { hidden: true }, "Yours");
	const own = new Map();
	const two = [["Same everywhere", ""], ["Its own", "own"]].map(([words, which]) => el("button", { onclick: () => pick(which) }, words));
	let isOwn = wearing() !== "";

	const wear = async (word, theme) => {
		const chosen = choose(word, theme);
		ring();
		await chosen;
		ring();
	};
	const press = (word, theme) => () => wear(word, theme);
	const cards = Object.entries(THEMES).map(([id, words]) => [id, card(words, false, press(id))]);

	function ring() {
		const now = wearing();
		for (const [id, one] of [...cards, ...[...own].map(([id, { one }]) => [id, one])]) one.setAttribute("aria-pressed", String(id === now));
		two.forEach((one, at) => one.setAttribute("aria-pressed", String(isOwn === (at === 1))));
	}
	function show() {
		box.replaceChildren(el("div.seg2", {}, two), ...(isOwn ? [el("div.thmbox", {}, list)] : []));
		ring();
		if (!isOwn) return;
		list.querySelector("[aria-pressed=true]")?.scrollIntoView({ block: "center" });
	}
	function pick(which) {
		if (isOwn === (which === "own")) return;
		isOwn = which === "own";
		show();
		if (!isOwn && wearing()) wear("");
	}

	list.append(...cards.map(([, one]) => one), yours);
	async function fill() {
		const keys = await ownThemes((theme) => {
			const id = `own-${theme.key}`;
			const old = own.get(id);
			if (old?.theme === theme) return;
			const one = card(theme.words, id === wearing(), press(id, theme));
			if (old) old.one.replaceWith(one);
			else list.append(one);
			own.set(id, { theme, one });
			yours.hidden = false;
		});
		for (const [id, { one }] of own) {
			if (keys.includes(id.slice(4))) continue;
			one.remove();
			own.delete(id);
		}
		yours.hidden = !own.size;
	}
	// One that is made or deleted while this is open.
	const again = () => (box.isConnected ? fill() : removeEventListener("look", again));
	addEventListener("look", again);
	fill();
	show();
	return box;
}

export function account(me, { picture, signOut }) {
	const end = el("div.end");
	const leave = async (event) => {
		event.currentTarget.disabled = true;
		if (!(await signOut())) end.replaceChildren(el("span.soft", {}, "Signing out needs internet"), out());
	};
	const out = () => el("button.k2.quiet", { onclick: ask }, icon("out", 1.05), "Sign out");
	function ask(event) {
		const count = unsent().length;
		if (!count) return leave(event);
		end.replaceChildren(
			el("span", {}, `${count === 1 ? "1 note isn't" : `${count} notes aren't`} sent. Signing out now, ${count === 1 ? "it is" : "they are"} lost.`),
			el("button.k2.bad", { onclick: leave }, icon("out", 1.05), "Sign out and lose ", count === 1 ? "it" : "them"),
			el("button.k2.quiet", { onclick: () => end.replaceChildren(out()) }, "Stay signed in"),
		);
	}
	end.append(out());
	return el(
		"div.acct.mat",
		{},
		el("div.who", {}, logo(), el("span.nm", {}, "Bombers"), picture),
		el("div.who", {}, face("big", me, me.picture), el("div.name", {}, me.name)),
		el("span.lbl", {}, "Theme"),
		themes(),
		end,
	);
}
