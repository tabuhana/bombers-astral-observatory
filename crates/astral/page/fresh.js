// A new version of the page. The browser fetches it unseen, and it is opened once nothing would be disturbed.
const { serviceWorker } = navigator;

export function fresh(mayOpen) {
	if (!serviceWorker) return;
	let isKnown = serviceWorker.controller !== null;
	let isOld = false;

	const open = () => isOld && !document.hidden && mayOpen() && location.reload();
	serviceWorker.addEventListener("controllerchange", () => {
		// The first one ever is this same version, only kept from now on.
		isOld ||= isKnown;
		isKnown = true;
		open();
	});
	// A page can stay open for days, and the browser itself only looks when one is opened.
	document.addEventListener("visibilitychange", () => {
		if (document.hidden) return;
		if (isOld) open();
		else serviceWorker.getRegistration().then((kept) => kept?.update()).catch(() => {});
	});
	addEventListener("load", async () => {
		const kept = await serviceWorker.register("/site/offline.js", { scope: "/" }).catch(() => null);
		// Opened just as the first one was being kept, a page has it but isn't told.
		isKnown ||= !!kept?.active;
	});
}
