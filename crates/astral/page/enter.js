// Getting in: scanned from Settings, Phone, or with Discord.
import { ask, picture } from "./astral.js";
import { el, face, icon, logo } from "./el.js";
import { unsentHere } from "./notes.js";

const CODE = /^[A-Za-z0-9_-]{20,64}$/;
const WAIT = 1500;
const BACK = {
	nobody: "There's no Bombers account for this Discord yet. It's made in Bombers on your PC.",
	elsewhere: "You began to sign in in another browser. Go on there, or begin again here.",
	no: "Discord didn't sign you in.",
	late: "That took too long. Begin again.",
	failed: "That didn't work. Try again in a moment.",
};
const OVER = "That code doesn't work any more. Show a new one on your PC and scan it.";
const WRONG = "Those weren't the digits. Show a new code on your PC and scan it.";
const NEEDS = "Signing in needs internet.";

/// What this is called in the list of devices.
export const device = (() => {
	const { userAgent } = navigator;
	const name = userAgent.match(/iPhone|iPad|Android/)?.[0] ?? (/Windows/.test(userAgent) ? "Browser on Windows" : "Browser");
	return { name, kind: /iPhone|Android.*Mobile/.test(userAgent) ? "phone" : "browser" };
})();

/// What the address brought along. It is taken out of the address at once.
export function brought() {
	const code = location.hash.slice(1);
	const back = new URLSearchParams(location.search).get("sign-in");
	if (code || location.search) history.replaceState(null, "", "/");
	return CODE.test(code) ? { code } : { back };
}

const main = document.querySelector("main");

function show(...inside) {
	main.className = "pg in";
	main.replaceChildren(el("div.mid.mat", {}, logo(256), ...inside));
}

/// Shows whatever there is to show until somebody is signed in, and then calls `signedIn`.
export function enter({ code, back }, signedIn) {
	let isOpen = true;
	const leave = () => {
		isOpen = false;
		sessionStorage.removeItem("digits");
		signedIn();
	};

	async function doors(says) {
		sessionStorage.removeItem("digits");
		const stay = el("input", { type: "checkbox", onchange: aim });
		const discord = el("a.wide-k.discord", {}, icon("discord", 1.3), "Sign in with Discord");
		const said = el("span.saying", { role: "status" }, says ?? "");
		function aim() {
			discord.href = `/site/sign-in?${new URLSearchParams({ stay: stay.checked ? "yes" : "no", ...device })}`;
		}
		aim();
		show(el("span.nmbig", {}, "Bombers"), said, discord, el("label.tick", {}, stay, el("span.bx", {}, icon("tick", 1)), "Stay signed in on this device"));
		const waits = await unsentHere();
		if (waits && isOpen && !says) said.textContent = `${waits === 1 ? "1 note isn't" : `${waits} notes aren't`} sent yet. Sign in within a week, or ${waits === 1 ? "it is" : "they are"} lost.`;
	}

	const noAnswer = (status) => (status === 200 ? OVER : `${NEEDS} Scan the code again when there is.`);

	async function whose() {
		const { status, said } = await ask("POST", "code/look", { code });
		if (said.says !== "theirs") return doors(noAnswer(status));
		const theirs = said.picture ? await picture("code/picture", "POST", { code }) : null;
		const yes = el("button.wide-k.acc", { onclick: go }, "Sign in");
		async function go() {
			yes.disabled = true;
			const { status, said } = await ask("POST", "code/take", { code, device });
			if (said.says === "digits") digits(said.digits);
			else doors(noAnswer(status));
		}
		show(face("whoav", said, theirs), el("div.nmbig", {}, said.name), yes, el("button.wide-k.quiet", { onclick: () => doors() }, "Not me"));
	}

	async function digits(two) {
		sessionStorage.setItem("digits", two);
		show(el("span", {}, "Type this on your PC"), el("div.huge", {}, two), el("span.soft", {}, "In Settings, Phone"));
		while (isOpen) {
			const { status, said } = await ask("POST", "code/wait");
			if (said.says === "signed-in") return leave();
			if (said.says === "no") return doors(WRONG);
			if (said.says === "over") return doors(OVER);
			if (status !== 200) await new Promise((done) => setTimeout(done, WAIT));
		}
	}

	const kept = sessionStorage.getItem("digits");
	if (code) whose();
	else if (kept && !back) digits(kept);
	else doors(BACK[back]);
}

/// Not known yet whether somebody is signed in, and no internet to ask.
export function away() {
	show(el("span.nmbig", {}, "Bombers"), el("span", {}, NEEDS));
}
