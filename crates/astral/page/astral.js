// All that is asked of Astral, as docs/features/phone-site-answers.md has it. Without an answer the status is 0.
let reached = navigator.onLine;

export const isReached = () => reached;

function heard(now) {
	if (now === reached) return;
	reached = now;
	dispatchEvent(new Event("reached"));
}

addEventListener("offline", () => heard(false));

const MINUTE = 60_000;
let quietUntil = 0;

async function fetched(method, path, more = {}) {
	if (Date.now() < quietUntil) return null;
	try {
		const answer = await fetch(`/site/${path}`, { method, cache: "no-store", ...more });
		if (answer.status === 429) quietUntil = Date.now() + MINUTE;
		heard(answer.status < 500);
		if (answer.status === 401 && path !== "me") dispatchEvent(new Event("signedout"));
		return answer;
	} catch {
		heard(false);
		return null;
	}
}

const asJson = (what) => (what === undefined ? {} : { body: JSON.stringify(what), headers: { "content-type": "application/json" } });

async function read(answer) {
	if (!answer) return { status: 0, said: {} };
	const isJson = answer.headers.get("content-type")?.startsWith("application/json");
	try {
		return { status: answer.status, said: (isJson && (await answer.json())) || {} };
	} catch {
		return { status: 0, said: {} };
	}
}

/// `said` is always there, and empty if nothing was.
export const ask = async (method, path, what) => read(await fetched(method, path, asJson(what)));
export const give = async (path, bytes, type) => read(await fetched("PUT", path, { body: bytes, headers: { "content-type": type } }));

/// A picture's bytes: null if it isn't there any more, undefined if it can't be had now.
export async function picture(path, method = "GET", what) {
	const answer = await fetched(method, path, asJson(what));
	if (answer?.status === 404) return null;
	return answer?.ok ? answer.arrayBuffer().catch(() => undefined) : undefined;
}

let line = null;

/// Hears what changes while the page is open. `on` has hello(), for all that may have been missed, look() and note(what).
export function listen(on) {
	hangUp();
	const mine = (line = new EventSource("/site/news"));
	mine.onmessage = ({ data }) => {
		const what = JSON.parse(data);
		if (what.says === "hello") {
			heard(true);
			on.hello();
		} else if (what.says === "look") on.look();
		else if (what.says === "note") on.note(what);
		else if (what.says === "signed-out") {
			hangUp();
			dispatchEvent(new Event("signedout"));
		}
	};
	mine.onerror = () => {
		if (mine !== line) return;
		heard(false);
		// By itself it connects again after a break, but not once it was refused.
		if (mine.readyState === EventSource.CLOSED) setTimeout(() => line === mine && refused(on), 15000);
	};
}

async function refused(on) {
	const { status } = await ask("GET", "me");
	if (status === 401) {
		hangUp();
		dispatchEvent(new Event("signedout"));
	} else if (line && !document.hidden) listen(on);
}

export function hangUp() {
	line?.close();
	line = null;
}
