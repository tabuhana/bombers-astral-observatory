import { look } from "./look.js";

export function clock(at) {
	const hour12 = look.hours === "12";
	return new Intl.DateTimeFormat("en-US", { hour: hour12 ? "numeric" : "2-digit", minute: "2-digit", hourCycle: hour12 ? "h12" : "h23" }).format(at);
}

const midnight = (at) => new Date(at).setHours(0, 0, 0, 0);

export function day(at) {
	const ago = Math.round((midnight(Date.now()) - midnight(at)) / 86400000);
	if (ago === 0) return "Today";
	if (ago === 1) return "Yesterday";
	const date = new Date(at);
	const two = (number) => String(number).padStart(2, "0");
	if (look.dates === "year") return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
	const month = new Intl.DateTimeFormat(look.language, { month: "long" }).format(at);
	return look.dates === "day" ? `${date.getDate()} ${month}` : `${month} ${date.getDate()}`;
}

export function long(seconds) {
	const whole = Math.max(0, Math.floor(seconds));
	return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, "0")}`;
}
