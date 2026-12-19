document.documentElement.dataset.os = /Macintosh/.test(navigator.userAgent) ? "macos" : /Windows/.test(navigator.userAgent) ? "windows" : "linux";

const tauri = window.__TAURI__;
const mock = tauri ? null : await import("./mock.js");

export const isMock = !tauri;

export function invoke(cmd, args = {}) {
	return tauri ? tauri.core.invoke(cmd, args) : mock.invoke(cmd, args);
}

export function listen(event, cb) {
	return tauri ? tauri.event.listen(event, (e) => cb(e.payload)) : mock.listen(event, cb);
}

export function fileUrl(absPath) {
	if (!absPath) return "";
	return tauri ? tauri.core.convertFileSrc(absPath) : mock.fileUrl(absPath);
}

const mediaBase = tauri ? await tauri.core.invoke("media_base").catch(() => "") : "";

/** Video and caption tracks go over the app's local HTTP server; WebKitGTK cannot play media from the asset scheme. */
export function mediaUrl(absPath) {
	if (!absPath) return "";
	return mediaBase ? mediaBase + absPath.split("/").map(encodeURIComponent).join("/") : fileUrl(absPath);
}

export function joinPath(dir, rel) {
	return rel.startsWith("/") ? rel : `${dir.replace(/\/$/, "")}/${rel}`;
}

export function fmtTime(ms) {
	const s = Math.max(0, Math.floor(ms / 1000));
	const h = Math.floor(s / 3600);
	const m = Math.floor((s % 3600) / 60);
	const ss = String(s % 60).padStart(2, "0");
	return h ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

export function esc(text) {
	return String(text ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
}

export function meter(level, n, opts = {}) {
	const lit = Math.round(Math.max(0, Math.min(1, level)) * n);
	let html = "";
	for (let i = 0; i < n; i++) {
		const cls = i >= lit ? "" : i >= n - 1 && opts.peak ? "peak" : i >= Math.ceil(n * 0.7) ? "hot" : "on";
		html += `<b class="${cls}"></b>`;
	}
	return html;
}

export function updateLogo(phase) {
	const logo = document.querySelector(".appbar .logo, .titlebar .logo, .capsule .logo");
	if (!logo) return;
	const recording = phase === "recording" || phase === "drawing";
	const src = recording ? "assets/logo-recording.svg" : "assets/logo.svg";
	if (logo.getAttribute("src") !== src) logo.src = src;
}
