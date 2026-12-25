// The kiosk's shell: shows one page full screen in a frame and owns every
// Tizen api on its behalf.
//
// What it posts to the page, each an object with a `kiosk` field:
//   { kiosk: "engine", userAgent, crossOriginIsolated, wasm, threads, simd }
//       once, when the page loads
//   { kiosk: "key", key, code, down }
//       each remote key, `key` a DOM name or Tizen's, ie `ArrowUp`, `ColorF0Red`
"use strict";

const STORED_URL = "url";
const RETRY_MS = 5000;

const page = document.getElementById("page");
const notice = document.getElementById("notice");
let shown = null;
let retry = null;

// The keys named here by number, their names being absent until registered or
// differing by Tizen version, ie red as `ColorF0Red` or `XF86Red`.
const TIZEN_KEYS = {
	403: "ColorF0Red",
	404: "ColorF1Green",
	405: "ColorF2Yellow",
	406: "ColorF3Blue",
	10009: "Back",
	10182: "Exit",
};

function report(title, url, detail) {
	page.hidden = true;
	notice.hidden = false;
	document.getElementById("title").textContent = title;
	document.getElementById("url").textContent = url || "";
	document.getElementById("detail").textContent = detail || "";
}

// Show `url` once it answers, saying so and trying again until it does. A
// frame reports a page that failed to load as loaded, so it is asked first.
async function show(url) {
	clearTimeout(retry);
	shown = url;
	try {
		await fetch(url, { mode: "no-cors", cache: "no-store" });
	} catch (error) {
		if (shown !== url) return;
		report("The page cannot be reached", url, String(error));
		retry = setTimeout(() => show(url), RETRY_MS);
		return;
	}
	if (shown !== url) return;
	notice.hidden = true;
	page.hidden = false;
	page.src = url;
}

// The url `kiosk-launch --url` leaves in the one folder the TV lets it write.
async function launchUrl() {
	try {
		const { packageId } = tizen.application.getCurrentApplication().appInfo;
		const file = await fetch(`file:///home/owner/share/tmp/sdk_tools/${packageId}.url`, { cache: "no-store" });
		const url = (await file.text()).trim();
		if (/^https?:\/\//.test(url)) return url;
	} catch (_) { /* none left, or not on a TV */ }
	return null;
}

// Show the url left for it, else the last one shown.
async function launch() {
	const url = (await launchUrl()) || localStorage.getItem(STORED_URL);
	if (!url) return report("No page yet", null, "Launch the kiosk with a url.");
	localStorage.setItem(STORED_URL, url);
	show(url);
}

function post(message) {
	if (!page.hidden && page.contentWindow) page.contentWindow.postMessage(message, "*");
}

function forward(event) {
	event.preventDefault();
	const key = TIZEN_KEYS[event.keyCode] || event.key;
	post({ kiosk: "key", key, code: event.keyCode, down: event.type === "keydown" });
}

function engine() {
	// each the smallest module using the feature: a shared memory, a v128
	const valid = (...bytes) => WebAssembly.validate(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, ...bytes]));
	const wasm = typeof WebAssembly === "object";
	return {
		kiosk: "engine",
		userAgent: navigator.userAgent,
		crossOriginIsolated: self.crossOriginIsolated === true,
		wasm,
		threads: wasm && typeof SharedArrayBuffer === "function" && valid(5, 4, 1, 3, 1, 1),
		simd: wasm && valid(1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11),
	};
}

// The keys an app must ask for: every one the TV has but those that would
// take the TV's own controls from its user.
function registerKeys() {
	const reserved = /^(Volume|Channel|Power|Home|Source|Menu|Tools|Info|Guide|Exit$)/;
	try {
		const names = tizen.tvinputdevice.getSupportedKeys().map(({ name }) => name);
		for (const name of names.filter((name) => !reserved.test(name))) {
			try { tizen.tvinputdevice.registerKey(name); } catch (_) { /* refused alone */ }
		}
	} catch (_) { /* not on a TV */ }
}

function keepAwake() {
	try {
		webapis.appcommon.setScreenSaver(webapis.appcommon.AppCommonScreenSaverState.SCREEN_SAVER_OFF);
	} catch (_) { /* not on a TV */ }
}

page.addEventListener("load", () => {
	if (page.hidden) return;
	post(engine());
	// the shell keeps the focus, since the keys of a focused frame are its own
	window.focus();
});
window.addEventListener("blur", () => setTimeout(() => window.focus(), 0));
window.addEventListener("keydown", forward);
window.addEventListener("keyup", forward);

registerKeys();
keepAwake();
launch();
