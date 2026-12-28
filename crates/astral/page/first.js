// Runs before anything is painted, so the last look is on from the start.
try {
	const { vars, says, plate } = JSON.parse(localStorage.getItem("look"));
	for (const [name, value] of Object.entries(vars)) document.documentElement.style.setProperty(name, value);
	Object.assign(document.documentElement.dataset, says);
	document.querySelector("meta[name=theme-color]").content = plate;
} catch {}
