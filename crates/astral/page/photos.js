import { MOST } from "./notes.js";

const AS_IT_IS = ["image/jpeg", "image/png"];
// Safari draws no more dots than this at once.
const DOTS = 16_000_000;
const SMALL = 480;

async function drawn(image, width, height, sharp) {
	const canvas = document.createElement("canvas");
	[canvas.width, canvas.height] = [Math.round(width), Math.round(height)];
	const pen = canvas.getContext("2d");
	pen.fillStyle = "#fff";
	pen.fillRect(0, 0, canvas.width, canvas.height);
	pen.imageSmoothingQuality = "high";
	pen.drawImage(image, 0, 0, canvas.width, canvas.height);
	const blob = await new Promise((done) => canvas.toBlob(done, "image/jpeg", sharp));
	canvas.width = 0;
	if (!blob) throw new Error("it can't be drawn");
	return blob.arrayBuffer();
}

async function smaller(image) {
	const { width, height } = image;
	let by = Math.min(1, Math.sqrt(DOTS / (width * height)));
	for (const sharp of [0.92, 0.85, 0.75]) {
		const bytes = await drawn(image, width * by, height * by, sharp);
		if (bytes.byteLength <= MOST.photo) return bytes;
	}
	for (by *= 0.7; ; by *= 0.7) {
		const bytes = await drawn(image, width * by, height * by, 0.75);
		if (bytes.byteLength <= MOST.photo) return bytes;
	}
}

/// The photo as it is if it can go so, else a JPEG of it. `small` is what the page shows.
export async function photo(file) {
	const image = await createImageBitmap(file);
	try {
		const along = Math.min(1, SMALL / Math.min(image.width, image.height));
		const small = await drawn(image, image.width * along, image.height * along, 0.85);
		const goes = AS_IT_IS.includes(file.type) && file.size <= MOST.photo;
		return { kind: "photo", type: goes ? file.type : "image/jpeg", bytes: goes ? await file.arrayBuffer() : await smaller(image), small };
	} finally {
		image.close();
	}
}
