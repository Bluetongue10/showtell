import { updateLogo, invoke, listen, fileUrl, fmtTime, esc } from "./api.js";
import { renderReview } from "./review.js";
import { icon } from "./icons.js";

const main = document.getElementById("main");
const modal = document.getElementById("modal");
const drawer = document.getElementById("library-drawer");
let state = null;
let setup = null;
let library = [];
let shown = "";
/**
 * What is open over the setup screen: null, "windows" (the window list), "library" (the drawer), "cadence" (the
 * custom cadence's field) or "preview" (the enlarged preview). Opening one closes the others. Browsing the window
 * list saves nothing until a row is picked.
 */
let open = null;
const OPENER = { windows: "#win-card", cadence: "#cad-custom", library: '[data-act="toggle-library"]', preview: '[data-act="expand-preview"]' };
const CADENCE_SLOT = "#cad-custom, #cad-pop";
let clock = { base: 0, at: 0, running: false };

const RECORDING = new Set(["countdown", "recording", "drawing", "paused"]);
/** Recording sizes by `Resolution` id. Their pixel sizes scale from the chosen display or window. */
const RESOLUTION = { native: "Native", "1080p": "1080p", "720p": "720p" };
const RESOLUTION_IDS = ["native", "1080p", "720p"];
const MAX_LONG = { native: Infinity, "1080p": 1920, "720p": 1280 };
const MODES = {
	walkthrough: { label: "Walkthrough", icon: "pen", about: "Narrate and draw for your agent." },
	meeting: { label: "Meeting", icon: "users", about: "Both sides of a call, with a live transcript." },
};
/** Screenshot cadences by the name settings use. Custom is saved as its seconds, such as "1.5". */
const CADENCE = {
	lite: { label: "Lite", secs: "2", about: "Skips screens you only pass through." },
	balanced: { label: "Balanced", secs: "0.5", about: "Good for most walkthroughs." },
	heavy: { label: "Heavy", secs: "0.25", about: "For fast clicking, up to 40 frames." },
};
const CUSTOM_LIMITS = { min: 0.2, max: 10 };
const cadenceOf = (saved) => CADENCE[saved] ?? { label: "Custom", secs: saved, about: `Choose ${CUSTOM_LIMITS.min} to ${CUSTOM_LIMITS.max} seconds.` };
/** The seconds Custom starts from: the last custom value this window saw. */
let customSecs = "1.5";
const MODE_ICON = { meeting: "users", walkthrough: "pen", import: "import" };
const MODE_WORD = { meeting: "meeting", walkthrough: "walkthrough", import: "imported" };

function scaleForResolution(pw, ph, id) {
	if (!pw || !ph) return { id, width: 0, height: 0 };
	const scale = Math.min(1, (MAX_LONG[id] ?? 1920) / Math.max(pw, ph));
	const even = (v) => Math.max(2, Math.round(v * scale)) & ~1;
	return { id, width: even(pw), height: even(ph) };
}

const size = (w, h) => `${w} × ${h}`;

function aspect(w, h) {
	if (!w || !h) return "";
	const known = [[16, 9], [16, 10], [21, 9], [32, 9], [4, 3], [3, 2], [5, 4], [9, 16], [10, 16]];
	const hit = known.find(([a, b]) => Math.abs(a / b - w / h) < 0.01);
	return hit ? `${hit[0]}:${hit[1]}` : `${(w / h).toFixed(2)}:1`;
}

function windowLabel(w) {
	const app = (w.app || "").trim();
	const title = (w.title || "").trim();
	if (!app) return title || w.id;
	if (!title || title.toLowerCase() === app.toLowerCase()) return app;
	return `${app} — ${title}`;
}

/** A display or window as the thing that records: its name, its screen area and its size in pixels. */
const asTarget = (kind, s) => ({
	kind, id: s.id, name: kind === "window" ? windowLabel(s) : s.name,
	area: [s.x ?? 0, s.y ?? 0, s.width || s.pixel_width, s.height || s.pixel_height], pw: s.pixel_width, ph: s.pixel_height,
});
const stillKey = (t) => `${t.kind}:${t.id}`;

/**
 * The open window a saved choice means, by the backend's rule (`resolve_source`): the same id, in decimal or hex, and
 * the same app. Ids are reused after an app or the machine restarts, so another app under the id is another window.
 */
function savedWindow(windows, { id, app }) {
	const name = (x) => (x ?? "").trim().toLowerCase();
	const hit = id ? windows.find((w) => w.id === id) ?? windows.find((w) => Number(w.id) === Number(id)) : null;
	return hit && (!name(app) || name(app) === name(hit.app)) ? hit : null;
}

/**
 * The saved choice and what records right now. `name` is the saved choice, even when it is gone, so the user
 * knows what comes back. `target` is what would record: the saved source, or the main display in its place.
 */
function resolveUiSource() {
	const sel = setup?.settings?.source || { kind: "display" };
	const displays = setup?.sources?.displays || [];
	const windows = setup?.sources?.windows || [];
	const base = setup?.display;
	const mainDisp = displays.find((d) => d.main) || displays[0]
		|| { id: base?.id || "", name: base?.name || "No display", main: true, pixel_width: base?.source?.width || 0, pixel_height: base?.source?.height || 0 };
	if (sel.kind === "window") {
		const hit = savedWindow(windows, sel);
		if (hit) return { kind: "window", id: hit.id, name: windowLabel(hit), missing: false, target: asTarget("window", hit) };
		const name = sel.app || sel.title ? windowLabel(sel) : "Closed window";
		return { kind: "window", id: sel.id || "", name, missing: true, target: asTarget("display", mainDisp) };
	}
	const hit = sel.id ? displays.find((d) => d.id === sel.id) : mainDisp;
	if (hit) return { kind: "display", id: hit.id, name: hit.name, missing: false, target: asTarget("display", hit) };
	return { kind: "display", id: sel.id, name: sel.name || `Display ${sel.id}`, missing: true, target: asTarget("display", mainDisp) };
}

/** The sentence that says the saved source is gone and what records instead. The backend's wording wins while it is current. */
function fallbackText(active) {
	if (!active.missing) return "";
	if (setup.source_fallback) return setup.source_fallback;
	return active.kind === "window"
		? `Window "${active.name}" is no longer open; recording ${active.target.name} instead.`
		: `Display "${active.name}" is no longer connected; recording ${active.target.name} instead.`;
}

/** A card thumbnail keeps the source's shape inside a 46 by 34 box, so wide and tall screens both read at a glance. */
function thumbBox(w, h) {
	const ar = w > 0 && h > 0 ? w / h : 16 / 9;
	const width = Math.min(46, 34 * ar);
	return `width:${Math.round(width)}px;height:${Math.round(width / ar)}px`;
}

function displayCards(active) {
	const cards = (setup.sources?.displays || []).map((d, i) => {
		const on = active.kind === "display" && !active.missing && active.id === d.id;
		return `<button class="src-card ${on ? "on" : ""}" data-pick-display="${esc(d.id)}" aria-pressed="${on}" title="${esc(d.name)} · ${size(d.pixel_width, d.pixel_height)}${d.main ? " · main display" : ""}">
			<img class="thumb" data-still="display:${esc(d.id)}" alt="" style="${thumbBox(d.pixel_width, d.pixel_height)}">
			<span class="sc-text"><span class="sc-name"><span class="num">${i + 1}</span><span class="nm">${esc(d.name)}</span></span><span class="sc-dims">${size(d.pixel_width, d.pixel_height)}</span></span></button>`;
	});
	if (active.kind === "display" && active.missing) {
		cards.push(`<div class="src-card on gone" title="${esc(fallbackText(active))}">${icon("display")}<span class="sc-text"><span class="sc-name"><span class="nm">${esc(active.name)}</span></span><span class="sc-dims">Not connected</span></span></div>`);
	}
	return cards.join("");
}

function windowCard(active) {
	if (active.kind !== "window") return `${icon("window")}<span class="sc-text"><span class="sc-name"><span class="nm">Window</span></span></span>`;
	if (active.missing) {
		const { app, title } = setup.settings.source;
		return `${icon("window")}<span class="sc-text"><span class="sc-name"><span class="nm">${esc(app || title || "Window")}</span></span><span class="sc-dims">Closed</span></span>`;
	}
	const w = setup.sources.windows.find((x) => x.id === active.id);
	return `<img class="thumb" data-still="window:${esc(w.id)}" alt="" style="${thumbBox(w.pixel_width, w.pixel_height)}">
		<span class="sc-text"><span class="sc-name"><span class="nm">${esc(w.app || w.title || "Window")}</span></span><span class="sc-dims">${size(w.pixel_width, w.pixel_height)}</span></span>`;
}

function windowRows(active) {
	return (setup.sources?.windows || []).map((w) => {
		const on = active.kind === "window" && !active.missing && active.id === w.id;
		return `<button class="source-opt ${on ? "on" : ""}" role="option" aria-selected="${on}" tabindex="-1" data-pick-window="${esc(w.id)}">${icon("window")}<span class="so-text"><span class="so-app">${esc(w.app || "Window")}</span><span class="so-title">${esc(w.title)}</span></span><span class="so-dims">${size(w.pixel_width, w.pixel_height)}</span>${on ? icon("check", "so-ck") : ""}</button>`;
	}).join("");
}

function railRows(s) {
	const mic = setup.mic?.device || "Default microphone";
	const row = (ic, name, sub, end, title) => `<div class="rrow" title="${esc(title)}">${icon(ic)}<div class="rt"><div class="rn">${name}</div><div class="rs" title="${sub}">${sub}</div></div>${end}</div>`;
	const sw = (k, label) => `<button class="toggle ${s[k] ? "on" : ""}" data-setting="${k}" role="switch" aria-label="${label}" aria-checked="${!!s[k]}"></button>`;
	return row("mic", "Mic", esc(mic), `<span class="rv">Always on</span>`, `Every recording includes the microphone: ${mic}.`)
		+ row("speaker", "System audio", s.system_audio ? esc(setup.system?.device || "Default output") : "Off", sw("system_audio", "System audio"), "What your computer plays, such as the other side of a call.")
		+ row("transcript", "Live transcript", "On this device", sw("live", "Live transcript"), "A transcript is always made on this device after you stop. Live also shows it on screen while you record.")
		+ (s.live ? `<div class="seg sub" role="group" aria-label="Live transcript layout">${[["side", "Side panel"], ["caption", "Caption bar"]].map(([id, label]) =>
			`<button data-setting="overlay_layout" data-value="${id}" aria-pressed="${s.overlay_layout === id}">${label}</button>`).join("")}</div>` : "");
}

const KEY_ATTRS = ["pickWindow", "pickDisplay", "act", "mode", "setting", "value"];
/** A selector that finds the same control after its markup is rebuilt. */
function focusKey(el) {
	const parts = KEY_ATTRS.filter((a) => el?.dataset?.[a] != null).map((a) => `[data-${a.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase())}="${CSS.escape(el.dataset[a])}"]`);
	return parts.join("") || null;
}

/** Replaces an element's markup only when it changed, so focused controls inside it survive. */
function setHTML(el, html) {
	if (el.dataset.html === html) return;
	el.dataset.html = html;
	el.innerHTML = html;
}

/** Brings the setup screen up to date in place, keeping focus and the window list's scroll. */
function syncSetup() {
	const root = main.querySelector(".setup");
	if (!root) return;
	const focused = root.contains(document.activeElement) ? document.activeElement : null;
	const key = focusKey(focused);
	const focusInPop = !!focused?.closest(".source-pop");
	const pop = root.querySelector(".source-pop");
	const list = pop.querySelector(".source-list");
	const scroll = list.scrollTop;

	const s = setup.settings;
	const active = resolveUiSource();
	const { pw, ph } = active.target;
	const resolutions = pw > 0 ? RESOLUTION_IDS.map((id) => scaleForResolution(pw, ph, id)) : setup.display.resolutions;
	const out = resolutions.find((r) => r.id === s.resolution) || resolutions[0];
	const windows = setup.sources?.windows || [];

	root.classList.toggle("expanded", open === "preview");
	const title = root.querySelector("#src-title");
	setHTML(title, esc(active.name));
	title.title = active.name;
	setHTML(root.querySelector("#src-dims"), active.missing
		? `<span class="tag amber">${active.kind === "window" ? "Closed" : "Not connected"}</span>`
		: `${size(pw, ph)}${aspect(pw, ph) ? ` · ${aspect(pw, ph)}` : ""}`);
	const warn = root.querySelector("#src-warn");
	setHTML(warn, active.missing ? `${icon("warn")}<span>${esc(fallbackText(active))}</span>` : "");
	warn.hidden = !active.missing;
	const expand = root.querySelector('[data-act="expand-preview"]');
	expand.setAttribute("aria-pressed", String(open === "preview"));
	expand.setAttribute("aria-label", open === "preview" ? "Shrink the preview" : "Enlarge the preview");
	expand.title = expand.getAttribute("aria-label");
	setHTML(expand, icon(open === "preview" ? "shrink" : "expand"));

	setHTML(root.querySelector("#disp-cards"), displayCards(active));
	const winCard = root.querySelector("#win-card");
	setHTML(winCard, windowCard(active));
	winCard.classList.toggle("on", active.kind === "window");
	winCard.classList.toggle("gone", active.kind === "window" && active.missing);
	winCard.setAttribute("aria-pressed", String(active.kind === "window"));
	winCard.setAttribute("aria-expanded", String(open === "windows"));
	winCard.title = active.kind === "window" ? active.name : "Record one window";

	pop.hidden = open !== "windows";
	setHTML(pop.querySelector(".pop-title"), `Choose a window <span class="faint">${windows.length} open</span>`);
	setHTML(list, windowRows(active));
	list.hidden = !windows.length;
	const empty = pop.querySelector(".source-empty");
	empty.hidden = !!windows.length;
	empty.textContent = "No open application windows found. Open one, then click Refresh.";
	const notes = setup.sources?.notes || [];
	setHTML(pop.querySelector(".source-notes"), notes.map((n) => `<p>${esc(n)}</p>`).join(""));
	pop.querySelector(".source-notes").hidden = !notes.length;
	const rows = [...list.children];
	const stop = rows.find((r) => r === document.activeElement) || rows.find((r) => r.classList.contains("on")) || rows[0];
	for (const r of rows) r.setAttribute("tabindex", r === stop ? "0" : "-1");
	list.scrollTop = scroll;

	setHTML(root.querySelector("#modes"), Object.entries(MODES).map(([id, m]) =>
		`<button data-mode="${id}" aria-pressed="${s.mode === id}">${icon(m.icon)}${m.label}</button>`).join(""));
	setHTML(root.querySelector("#mode-about"), MODES[s.mode]?.about || "");
	setHTML(root.querySelector("#rows"), railRows(s));
	const cadence = cadenceOf(s.screenshot_cadence);
	const custom = !CADENCE[s.screenshot_cadence];
	if (custom) customSecs = s.screenshot_cadence;
	setHTML(root.querySelector("#cad-value"), `${esc(cadence.secs)}s`);
	for (const b of root.querySelectorAll("#cad-seg [data-value]")) b.setAttribute("aria-pressed", String(b.dataset.value === s.screenshot_cadence));
	const customBtn = root.querySelector("#cad-custom");
	customBtn.setAttribute("aria-pressed", String(custom));
	customBtn.setAttribute("aria-expanded", String(open === "cadence"));
	root.querySelector("#cad-pop").hidden = open !== "cadence";
	root.querySelector("#cad-secs").setAttribute("aria-valuenow", customSecs);
	setHTML(root.querySelector("#cad-about"), `<span class="probe">A ${esc(cadence.secs)}s probe. </span>${esc(cadence.about)}`);
	setHTML(root.querySelector("#res-seg"), resolutions.map((r) =>
		`<button data-setting="resolution" data-value="${r.id}" aria-pressed="${r.id === s.resolution}" title="${size(r.width, r.height)}">${RESOLUTION[r.id]}</button>`).join(""));
	const parts = (...xs) => xs.map((x) => `<span>${esc(x)}</span>`).join(" · ");
	setHTML(root.querySelector("#summary"), `<div>${parts(active.target.name, size(out.width, out.height), `${setup.display.fps} fps`)}</div>`
		+ `<div>${parts(s.system_audio ? "Mic + system audio" : "Mic", s.live ? "live transcript" : "transcript after stop")}</div>`
		+ `<div>${parts(cadence.label, `${cadence.secs}s cadence`)}</div>`);

	if (focused && !focused.isConnected) {
		const again = key && root.querySelector(key);
		if (again && !again.closest("[hidden]")) again.focus();
		else if (open === "windows" && focusInPop) focusFirstRow(pop);
	}
	fit();
	paintPreview();
}

/** Source cards drop their thumbnails when that keeps them on one row; the preview above already shows the chosen one. */
function fitCards() {
	const row = main.querySelector(".sources");
	if (!row) return;
	const items = [...row.querySelectorAll(":scope > .disp-cards > *, :scope > .win-slot, :scope > .region")];
	const wraps = () => items.some((el) => el.getBoundingClientRect().top !== items[0].getBoundingClientRect().top);
	row.classList.remove("tight");
	if (!wraps()) return;
	row.classList.add("tight");
	if (wraps()) row.classList.remove("tight");
}

/** The cadence's hint line shows only when the rail has room for it, so Start and the summary always stay in view. */
function fitRail() {
	const rail = main.querySelector(".rail");
	if (!rail) return;
	const about = rail.querySelector("#cad-about");
	about.hidden = false;
	about.hidden = rail.scrollHeight > rail.clientHeight;
}

function fit() {
	fitCards();
	fitRail();
}
window.addEventListener("resize", fit);
document.fonts.addEventListener("loadingdone", fit);

// Live preview. Each source has one still at a time and one request in flight. The source that would record
// refreshes about once a second, the other display cards every 15 s, and nothing is asked for outside the
// visible setup screen. The backend refuses too, so a hidden or recording panel grabs nothing.
const PREVIEW_EVERY = { live: 1000, card: 15000 };
/** The shortest wait before asking again for a still that was refused. "paused" also means the backend was busy, which passes quickly. */
const RETRY = { paused: 1000, failed: 5000 };
/** The backend grabs two stills at once and refuses a third, so the page waits for a free slot instead. */
const MAX_GRABS = 2;
let grabs = 0;
/** Stills by source key ("display:HDMI-1"): `{ image, tag, width, height, taken_ms, busy, next, area, max, failed }`. `failed` says why the last grab gave none. */
const stills = new Map();
/** Why this system has no stills for any source, once the backend has said so. */
let unsupported = null;
/**
 * A chosen window can move or close while the panel is not in use, and its area comes from the list of sources.
 * Listing starts two processes per open window, too many for every second, so it follows the preview: soon after a
 * still shows a change or fails, and rarely while the screen stays the same, in case the change was out of sight.
 */
const LIST_EVERY = { changed: 3000, same: 15000 };
/** When the sources were last listed (Infinity while that runs), and whether a still changed or failed since it began. */
const listed = { at: 0, changed: false };
/** The source key the preview was last painted for. */
let paintedLive = null;

function liveEdge(target) {
	const box = main.querySelector("#shot")?.getBoundingClientRect();
	if (!box?.width || !target.pw) return 960;
	const fit = Math.min(box.width / target.pw, box.height / target.ph);
	const edge = Math.max(target.pw, target.ph) * fit * (window.devicePixelRatio || 1);
	return Math.min(1600, Math.max(320, Math.ceil(edge / 160) * 160));
}

function previewJobs() {
	if (!setup || state?.phase !== "idle" || document.visibilityState !== "visible" || unsupported || !main.querySelector(".setup")) return [];
	const live = resolveUiSource().target;
	if (!live.pw) return [];
	const jobs = [{ key: stillKey(live), area: live.area, max: liveEdge(live), every: PREVIEW_EVERY.live }];
	if (main.querySelector(".sources.tight")) return jobs;
	for (const d of setup.sources?.displays || []) {
		const t = asTarget("display", d);
		if (stillKey(t) !== jobs[0].key) jobs.push({ key: stillKey(t), area: t.area, max: 240, every: PREVIEW_EVERY.card });
	}
	return jobs;
}

function fetchStill(job) {
	const s = stills.get(job.key) || {};
	stills.set(job.key, s);
	// A window that moved, or a card that is now the preview and needs a larger still, is asked for at once.
	const now = performance.now(), area = job.area.join();
	if (s.busy || grabs >= MAX_GRABS || (s.area === area && s.max === job.max && now < s.next)) return;
	Object.assign(s, { busy: true, next: now + job.every, area, max: job.max });
	grabs++;
	invoke("preview_source", { area: job.area, maxEdge: job.max, known: s.tag })
		.then((still) => {
			// No image means it would look the same as the one we have.
			Object.assign(s, still, { image: still.image || s.image, failed: null });
			if (still.image) listed.changed = true;
		})
		.catch((err) => {
			if (err?.kind === "unsupported") unsupported = err.message;
			if (err?.kind === "paused") s.next = performance.now() + RETRY.paused;
			if (err?.kind === "failed") {
				s.failed = err.message;
				listed.changed = true;
				s.next = Math.max(s.next, performance.now() + RETRY.failed);
			}
		})
		.finally(() => {
			s.busy = false;
			grabs--;
			paintPreview();
			fetchDueStills();
		});
}

/** The preview comes first in the list, so it takes the next free slot before any card. */
function fetchDueStills() {
	const jobs = previewJobs();
	for (const job of jobs) fetchStill(job);
	// An open window list stays as it is, so no row moves from under the pointer.
	if (!jobs.length || setup.settings.source?.kind !== "window" || open === "windows") return;
	if (performance.now() - listed.at >= (listed.changed ? LIST_EVERY.changed : LIST_EVERY.same)) refreshSources({ silent: true });
}
setInterval(fetchDueStills, 250);
document.addEventListener("visibilitychange", fetchDueStills);

/** Puts the newest stills into the preview and the cards, and says what the preview is showing. */
function paintPreview() {
	const root = main.querySelector(".setup");
	if (!root) return;
	const target = resolveUiSource().target;
	const live = stills.get(stillKey(target));
	const img = root.querySelector("#live-img");
	const ph = root.querySelector("#shot-ph");
	root.querySelector("#shot").style.setProperty("--ar", target.pw && target.ph ? target.pw / target.ph : 1.6);
	if (live?.width) img.style.setProperty("--ar", live.width / live.height);
	const failed = live?.failed;
	const why = unsupported || failed;
	if (live?.image && !unsupported) {
		if (img.getAttribute("src") !== live.image) img.src = live.image;
		img.hidden = false;
		ph.hidden = true;
	} else {
		img.hidden = true;
		ph.hidden = false;
		setHTML(ph, why
			? `${icon(target.kind === "window" ? "window" : "display")}<b>${esc(target.name)}</b><span>${esc(why)}</span>${!unsupported ? "<span>Trying again in a few seconds.</span>" : ""}`
			: `<span>Starting the preview…</span>`);
	}
	const badge = root.querySelector("#live-badge");
	badge.className = `live-badge ${unsupported ? "off" : failed ? "bad" : live?.image ? "" : "wait"}`;
	setHTML(badge, `<i></i>${unsupported ? "No live preview" : failed ? "Preview failed" : "Live preview"}`);
	badge.title = why || (live?.taken_ms ? `Updated ${new Date(live.taken_ms).toLocaleTimeString()}` : "");
	for (const t of root.querySelectorAll("img[data-still]")) {
		const s = stills.get(t.dataset.still);
		if (s?.image && !unsupported && t.getAttribute("src") !== s.image) t.src = s.image;
	}
	// With no stills to show, cards lose their empty thumbnails, which can change whether they fit one row.
	if (root.classList.contains("nostills") !== !!unsupported) {
		root.classList.toggle("nostills", !!unsupported);
		fitCards();
	}
	if (paintedLive !== stillKey(target)) {
		paintedLive = stillKey(target);
		fetchDueStills();
	}
}

function focusRow(row) {
	for (const r of row.parentElement.children) r.setAttribute("tabindex", r === row ? "0" : "-1");
	row.focus();
}

function focusFirstRow(pop) {
	const rows = [...pop.querySelectorAll('[role="option"]')];
	const row = rows.find((r) => r.getAttribute("aria-selected") === "true") || rows[0];
	if (row) focusRow(row);
	else pop.querySelector("[data-act]").focus();
}

function openPanel(next) {
	open = next;
	drawer.hidden = open !== "library";
	document.querySelector('[data-act="toggle-library"]').setAttribute("aria-expanded", String(open === "library"));
	syncSetup();
	if (open === "windows") {
		focusFirstRow(main.querySelector(".source-pop"));
		refreshSources({ silent: true });
	} else if (open === "cadence") {
		const field = main.querySelector("#cad-secs");
		field.value = customSecs;
		noteCustom("");
		field.select();
	} else if (open === "library") {
		(drawer.querySelector(".rec-item.on") || drawer.querySelector(".rec-item") || drawer.querySelector('[data-act="import"]')).focus();
		// A recording added from outside the app sends no event.
		refreshLibrary();
	}
}

function closeOpen({ returnFocus = false } = {}) {
	const was = open;
	if (!was) return;
	open = null;
	drawer.hidden = true;
	document.querySelector('[data-act="toggle-library"]').setAttribute("aria-expanded", "false");
	syncSetup();
	if (returnFocus) document.querySelector(OPENER[was])?.focus();
}

function saveSource(source) {
	setup.settings = { ...setup.settings, source };
	setup.source_fallback = null;
	if (open === "windows") closeOpen({ returnFocus: true });
	else syncSetup();
	return call("set_settings", { settings: setup.settings });
}

function saveCadence(cadence) {
	if (cadence === setup.settings.screenshot_cadence) return;
	setup.settings = { ...setup.settings, screenshot_cadence: cadence };
	syncSetup();
	return call("set_settings", { settings: setup.settings });
}

/** Says why the cadence is not the number in the field, or with no reason, what the field takes. */
function noteCustom(why) {
	main.querySelector("#cad-secs").setAttribute("aria-invalid", String(!!why));
	const note = main.querySelector("#cad-note");
	note.classList.toggle("bad", !!why);
	note.textContent = why || `${CUSTOM_LIMITS.min} to ${CUSTOM_LIMITS.max}. Below ${CADENCE.balanced.secs}, up to 40 frames.`;
}

/** The seconds in the custom field, written with a decimal point or comma, or null when it is not a number. */
function readCustom(field) {
	const text = field.value.trim().replace(",", ".");
	return text && Number.isFinite(Number(text)) ? Number(text) : null;
}
const clampCustom = (secs) => Math.min(CUSTOM_LIMITS.max, Math.max(CUSTOM_LIMITS.min, secs));

/**
 * Saves the custom cadence as it is typed, so a recording started by shortcut uses what the rail shows.
 * The backend refuses a value outside the limits along with every other setting, so the nearest limit is saved instead.
 */
function typeCustom(field) {
	const typed = readCustom(field);
	if (typed === null) return noteCustom(`Type a number. Still ${customSecs}s.`);
	const secs = clampCustom(Math.round(typed * 100) / 100);
	saveCadence(String(secs));
	noteCustom(typed < CUSTOM_LIMITS.min ? `${secs}s is the shortest.` : typed > CUSTOM_LIMITS.max ? `${secs}s is the longest.` : "");
}

/** The arrow keys go to the next tenth of a second up or down, as in a number field. */
function stepCustom(field, key) {
	const hundredths = Math.round((readCustom(field) ?? Number(customSecs)) * 100);
	const tenths = key === "ArrowUp" ? Math.floor(hundredths / 10) + 1 : Math.ceil(hundredths / 10) - 1;
	field.value = clampCustom(tenths / 10);
	typeCustom(field);
}

const call = (cmd, args) => invoke(cmd, args).catch((err) => { toast({ text: `${cmd} failed`, detail: String(err), bad: true }); throw err; });

export function toast({ text, detail, bad }) {
	const el = document.createElement("div");
	el.className = "toast";
	el.innerHTML = `<span class="ok" style="${bad ? "background:var(--rec);color:#fff" : ""}"><span class="i ${bad ? "i-close" : "i-check"}"></span></span>${esc(text)}${detail ? `<em>· ${esc(detail)}</em>` : ""}`;
	document.getElementById("toasts").appendChild(el);
	setTimeout(() => el.remove(), 2600);
}

/** Stays open while its action runs, because that cannot be cancelled. An action with a `busy` label shows it meanwhile.
 *  An action that fails leaves it open and says why in it. */
export function openDialog({ title, body, actions, onAction }) {
	modal.innerHTML = `<div class="retro"><div class="titlebar"><span>${esc(title)}</span><span class="grow"></span><span class="ctl"><i data-act="cancel"></i></span></div>
		<div class="body">${body}<p class="rfail" role="alert"></p></div>
		<div class="actions">${actions.map((a) => `<button class="rbtn ${a.def ? "def" : ""}" data-act="${a.act}">${esc(a.label)}</button>`).join("")}</div></div>`;
	modal.classList.add("open");
	const close = () => { modal.classList.remove("open"); modal.innerHTML = ""; };
	let working = false;
	modal.onclick = async (e) => {
		if (working) return;
		const act = e.target.closest("[data-act]")?.dataset.act;
		if (!act) return;
		if (act === "cancel") return close();
		const blank = [...modal.querySelectorAll("input[required]")].find((i) => !i.value.trim());
		if (blank) {
			blank.setAttribute("aria-invalid", "true");
			return blank.focus();
		}
		const values = Object.fromEntries([...modal.querySelectorAll("input[name]")].map((i) => [i.name, i.value.trim()]));
		const { label, busy } = actions.find((a) => a.act === act);
		const button = modal.querySelector(`.actions [data-act="${act}"]`);
		const work = (on) => {
			working = on;
			for (const b of modal.querySelectorAll("button")) b.disabled = on;
			button.textContent = on && busy ? busy : label;
		};
		const failed = modal.querySelector(".rfail");
		failed.textContent = "";
		work(true);
		try { await onAction(act, values); close(); } catch (err) {
			work(false);
			failed.textContent = String(err);
			modal.querySelector("input")?.focus();
		}
	};
	modal.onkeydown = (e) => { if (e.key === "Escape" && !working) close(); if (e.key === "Enter") modal.querySelector(".rbtn.def")?.click(); };
	modal.oninput = (e) => e.target.removeAttribute("aria-invalid");
	(modal.querySelector("input") ?? modal.querySelector(".def"))?.focus();
}

function importDialog() {
	openDialog({
		title: "showtell · import",
		body: `Make a bundle from a recording you already have and its transcript. Both files are needed.
			<label class="rlabel">Video file<input class="rfield" name="video" placeholder="/path/to/call.mp4" required></label>
			<label class="rlabel">Transcript (.vtt, .srt, .txt)<input class="rfield" name="transcript" placeholder="/path/to/call.zoom.vtt" required></label>`,
		actions: [{ act: "cancel", label: "Cancel" }, { act: "import", label: "Import", busy: "Importing…", def: true }],
		onAction: async (_, v) => {
			const path = await invoke("import_media", v);
			await invoke("open_bundle", { path });
			refreshLibrary();
		},
	});
}

async function refreshLibrary() {
	library = await invoke("list_library").catch(() => library);
	renderLibrary();
}

function thumbArt(item) {
	if (item.thumb) return `<div class="th"><img src="${esc(fileUrl(item.thumb))}" alt=""></div>`;
	if (item.mode !== "walkthrough") return `<div class="th meet"><i style="left:5px;background:var(--spk-a)"></i><i style="left:20px;background:var(--spk-b)"></i><i style="left:35px;background:var(--mint-ink)"></i></div>`;
	return `<div class="th clouds"></div>`;
}

function renderLibrary() {
	const n = library.length;
	const count = document.getElementById("lib-count");
	count.textContent = n;
	count.hidden = !n;
	document.getElementById("lib-total").textContent = `${n} recording${n === 1 ? "" : "s"}`;
	const active = state?.phase === "review" ? state.review_path : null;
	const dir = setup?.library_dir?.replace(/^\/home\/[^/]+/, "~") || "the library folder";
	const list = document.getElementById("library");
	const focused = list.contains(document.activeElement) ? document.activeElement.dataset.path : null;
	setHTML(list, n ? library.map((it) => `
		<button class="rec-item ${it.path === active ? "on" : ""}" data-path="${esc(it.path)}">
			${thumbArt(it)}
			<div class="rec-text"><div class="tt">${esc(it.title)}</div><div class="mt">${icon(MODE_ICON[it.mode] || "pen")}${MODE_WORD[it.mode] || esc(it.mode)} · ${fmtTime(it.duration_ms)}</div></div>
		</button>`).join("") : `<div class="empty">No recordings yet. They land in ${esc(dir)}.</div>`);
	if (focused && !list.contains(document.activeElement)) {
		([...list.querySelectorAll(".rec-item")].find((it) => it.dataset.path === focused) ?? drawer.querySelector('[data-act="import"]')).focus();
	}
}

function renderChrome() {
	if (!setup) return;
	const t = setup.transcriber;
	const engine = document.getElementById("engine");
	engine.innerHTML = `${icon("shield")}<span>On device</span>${state.transcriber_ready ? "" : `<span class="wait">· loading transcriber</span>`}`;
	engine.title = `Recording and transcription stay on this device. Transcriber ${state.transcriber_ready ? "ready" : "loading"}: ${t.model} · ${t.backend}`;
	document.getElementById("lib-dir").textContent = setup.library_dir.replace(/^\/home\/[^/]+/, "~");
	document.getElementById("lib-dir").title = setup.library_dir;
	document.getElementById("lib-free").textContent = `${Math.round(setup.free_gb)} GB free`;
}

const kbds = (keys) => keys.map((k) => `<span class="kbd">${esc(k)}</span>`).join("");
const shortcut = (action) => setup?.shortcuts.find((s) => s.action === action)?.keys || [];

/** macOS first run: what is missing before a recording can start, and where to turn it on. */
function missingAccess() {
	const p = setup?.permissions;
	if (!p) return [];
	const out = [];
	if (!p.ffmpeg) out.push({ name: "ffmpeg", how: "Install it with Homebrew: brew install ffmpeg. Then click Check again." });
	if (!p.screen) out.push({ name: "Screen Recording", how: "Turn on showtell in Screen Recording, then quit and reopen showtell.", pane: "screen" });
	if (p.mic !== "granted") out.push({ name: "Microphone", how: "Turn on showtell in Microphone.", pane: "mic" });
	return out;
}

function renderAccess(missing) {
	const rows = missing.map((m) => `<li><b>${esc(m.name)}.</b> ${esc(m.how)}${m.pane ? ` <button class="rbtn" data-privacy="${m.pane}">Open ${esc(m.name)} settings</button>` : ""}</li>`).join("");
	main.innerHTML = `<div class="centred">
		<div class="retro">
			<div class="titlebar"><span>showtell · first run</span><span class="grow"></span><span class="ctl"><i></i></span></div>
			<div class="body">${WARN}<div><div class="bt">showtell needs access before it can record</div><ul class="access">${rows}</ul><div class="rnote">Recording and transcription stay on this Mac.</div></div></div>
			<div class="actions"><button class="rbtn" data-act="check-access">Check again</button><button class="rbtn def" data-act="request-access">Allow access</button></div>
		</div>
	</div>`;
}

function renderSetup() {
	const missing = missingAccess();
	if (missing.length) return renderAccess(missing);
	main.innerHTML = `<div class="setup">
		<section class="stage" aria-label="What will be recorded">
			<div class="stage-hd"><h1 class="heading src-title" id="src-title"></h1><span class="src-dims" id="src-dims"></span></div>
			<div class="src-warn" id="src-warn" role="status" hidden></div>
			<div class="preview dotgrid">
				<span class="live-badge" id="live-badge"></span>
				<button class="iconbtn expand" data-act="expand-preview" aria-pressed="false"></button>
				<div class="shot" id="shot"><img id="live-img" alt="Live preview of what will be recorded" hidden><div class="shot-ph" id="shot-ph"></div></div>
			</div>
			<div class="sources" role="group" aria-label="What to record">
				<div class="disp-cards" id="disp-cards"></div>
				<div class="win-slot">
					<button class="src-card win-card" id="win-card" data-act="toggle-windows" aria-haspopup="listbox" aria-expanded="false"></button>
					<div class="card source-pop" hidden>
						<div class="source-pop-hd"><span class="pop-title"></span><button class="btn ghost sm" data-act="refresh-sources">${icon("refresh")}Refresh</button></div>
						<div class="source-list" role="listbox" aria-label="Open windows"></div>
						<div class="source-empty"></div>
						<div class="source-notes"></div>
					</div>
				</div>
				<button class="src-card region" aria-disabled="true" title="Recording a region of the screen is not in this build.">${icon("region")}<span class="sc-text"><span class="sc-name"><span class="nm">Region</span></span><span class="sc-dims">Not yet</span></span></button>
			</div>
		</section>
		<section class="rail" aria-label="Recording settings">
			<h2 class="heading">Recording mode</h2>
			<div class="seg modes" id="modes" role="group" aria-label="Recording mode"></div>
			<p class="mode-about" id="mode-about"></p>
			<div class="rows" id="rows"></div>
			<div class="opt" id="cad-opt">
				<div class="label">Screenshot cadence<span class="value" id="cad-value"></span></div>
				<div class="cad-slot">
					<div class="seg cad" id="cad-seg" role="group" aria-label="Screenshot cadence">
						${Object.entries(CADENCE).map(([id, c]) => `<button data-setting="screenshot_cadence" data-value="${id}" title="A ${c.secs}s probe. ${c.about}">${c.label}</button>`).join("")}
						<button id="cad-custom" data-act="custom-cadence" aria-haspopup="dialog" aria-controls="cad-pop" title="Set your own probe, ${CUSTOM_LIMITS.min} to ${CUSTOM_LIMITS.max} seconds.">Custom${icon("chevron")}</button>
					</div>
					<div class="card cad-pop" id="cad-pop" role="dialog" aria-label="Custom screenshot cadence" hidden>
						<!-- Not type="number": WebKitGTK drops a decimal comma there, so "0,5" would read as 5. -->
						<label>Probe every<input id="cad-secs" type="text" inputmode="decimal" role="spinbutton" aria-valuemin="${CUSTOM_LIMITS.min}" aria-valuemax="${CUSTOM_LIMITS.max}" autocomplete="off" spellcheck="false" aria-describedby="cad-note">seconds</label>
						<p id="cad-note" role="status"></p>
					</div>
				</div>
				<p class="cad-about" id="cad-about"></p>
			</div>
			<div class="opt" id="res-opt"><div class="label">Resolution</div><div class="seg dark" id="res-seg" role="group" aria-label="Resolution"></div></div>
			<button class="btn rec start" data-act="start"><span class="start-main"><span class="dot"></span>Start recording</span><span class="keys" title="Starts and stops recording from any app">${kbds(shortcut("toggle"))}</span></button>
			<div class="summary" id="summary"></div>
		</section>
	</div>`;
	syncSetup();
}

function renderRecording() {
	const paused = state.phase === "paused";
	const label = { countdown: "Starting", recording: "Recording", drawing: "Drawing", paused: "Paused" }[state.phase];
	main.innerHTML = `<div class="centred">
		<span class="pill"><span class="i i-rec" style="color:${paused ? "var(--ink-amber)" : "var(--rec)"}"></span>${state.mode === "meeting" ? "meeting" : "walkthrough"} <span class="dot"></span> ${state.system_audio ? "mic + system audio" : "microphone"}</span>
		<h1 class="heading">${label}</h1>
		<div class="recline"><span class="i i-rec recdot x2" style="color:var(--rec);${paused ? "visibility:hidden" : ""}"></span><span class="bigtime ${paused ? "paused" : ""}" id="bigtime">${state.phase === "countdown" ? state.countdown : fmtTime(state.elapsed_ms)}</span></div>
		<div style="display:flex;gap:8px">
			${state.phase === "countdown" ? `<button class="btn ghost" data-act="stop">Cancel</button>` : `<button class="btn ghost" data-act="pause"><span class="i i-${paused ? "play" : "pause"}"></span>${paused ? "Resume" : "Pause"}</button>
			<button class="btn rec" data-act="stop"><span class="i i-stop"></span>Stop and save</button>`}
		</div>
		<div class="sub">${kbds(shortcut("toggle"))} stops from anywhere</div>
	</div>`;
}

function renderProcessing() {
	const p = state.processing;
	if (!p) { main.innerHTML = `<div class="centred"><h1 class="heading">Processing</h1></div>`; return; }
	const pct = Math.round((p.progress || 0) * 100);
	const segs = 24, lit = Math.round((p.progress || 0) * segs);
	const bar = Array.from({ length: segs }, (_, i) => `<i class="${i < lit - 1 ? "on" : i === lit - 1 ? "edge" : ""}"></i>`).join("");
	const steps = p.steps.map((s) => `
		<div class="step ${s.status}"><span class="st">${s.status === "done" ? `<span class="i i-check"></span>` : s.status === "failed" ? `<span class="i i-close"></span>` : ""}</span>${esc(s.name)}<span class="r">${s.status === "running" ? `${pct}%` : esc(s.detail || "")}</span></div>
		${s.status === "running" ? `<div class="bar">${bar}</div>` : ""}`).join("");
	const eta = p.eta_s == null ? "estimating…" : p.eta_s < 60 ? `about ${Math.max(1, Math.round(p.eta_s))} s left` : `about ${Math.round(p.eta_s / 60)} min left`;
	main.innerHTML = `<div class="centred">
		<h1 class="heading">Making the bundle</h1>
		<div class="card proc">
			<div class="hd"><span class="tt">${esc(p.title)}</span><span class="tag">${p.duration_ms ? fmtTime(p.duration_ms) : "Measuring…"}</span></div>
			${steps}
			<div class="ft"><span>${eta}</span><span class="faint">${esc(setup.transcriber.model)} · ${esc(setup.transcriber.backend)}</span></div>
		</div>
		<div class="sub">${state.closing ? "" : "Review opens when the bundle is ready."}</div>
	</div>`;
}

const WARN = `<span class="warn-ic">${icon("warn")}</span>`;

function renderError() {
	const e = state.error || { step: "unknown step", message: "Something went wrong." };
	const message = e.message.startsWith("ffmpeg ") ? e.message.split(": ").at(-1) : e.message;
	main.innerHTML = `<div class="centred">
		<div class="retro err">
			<div class="titlebar"><span>showtell · ${esc(e.step)}</span><span class="grow"></span><span class="ctl"><i></i></span></div>
			<div class="body">${WARN}<div><div class="bt">${esc(e.step[0].toUpperCase() + e.step.slice(1))} failed</div><div>${esc(message)}</div>${message !== e.message ? `<details><summary>Command details</summary>${esc(e.message)}</details>` : ""}<div class="rnote">${state.can_reprocess ? "Retry processes the saved capture again." : "Check the inputs before starting a new recording."}</div></div></div>
			<div class="actions"><button class="rbtn" data-act="idle">Back</button><button class="rbtn def" data-act="${state.can_reprocess ? "retry" : "start"}">${state.can_reprocess ? "Retry" : "Try again"}</button></div>
		</div>
	</div>`;
}

function render() {
	const key = state.phase === "review" ? `review:${state.review_path}` : RECORDING.has(state.phase) ? `rec:${state.phase}` : state.phase;
	if (state.phase === "processing") { shown = key; renderProcessing(); }
	else if (key !== shown) {
		shown = key;
		closeOpen();
		if (state.phase === "idle") renderSetup();
		else if (RECORDING.has(state.phase)) renderRecording();
		else if (state.phase === "review") renderReview(main, state.review_path, { call, toast, openDialog, refreshLibrary });
		else if (state.phase === "error") renderError();
	}
	if (state.phase === "countdown") document.getElementById("bigtime").textContent = state.countdown;
}

function apply(next) {
	if (!setup) return;
	const refresh = state?.transcriber_ready !== next.transcriber_ready;
	const selectionChanged = state?.review_path !== next.review_path;
	const cutShort = next.phase === "processing" && next.notice && next.notice !== state?.notice;
	state = next;
	if (refresh) renderChrome();
	if (selectionChanged) renderLibrary();
	updateLogo(next.phase);
	const busy = next.phase === "processing" ? "making this recording" : "importing this video";
	setHTML(document.getElementById("closing"), next.closing ? `${WARN}<span><b>showtell is still ${busy}.</b> It closes by itself when that is done.</span>` : "");
	clock = { base: state.elapsed_ms || 0, at: performance.now(), running: state.phase === "recording" || state.phase === "drawing" };
	render();
	// Processing can be over in seconds, so this stays until it has been read.
	if (cutShort) openDialog({ title: "showtell · recording cut short", body: esc(next.notice), actions: [{ act: "cancel", label: "OK", def: true }] });
}

setInterval(() => {
	const el = document.getElementById("bigtime");
	if (el && clock.running) el.textContent = fmtTime(clock.base + performance.now() - clock.at);
}, 250);

/** Rediscovers displays and windows while the setup screen shows, and updates it in place. */
async function refreshSources({ silent = false } = {}) {
	if (!setup || state?.phase !== "idle") return;
	Object.assign(listed, { at: Infinity, changed: false });
	const found = await (silent ? invoke("list_sources").catch(() => null) : call("list_sources")).finally(() => { listed.at = performance.now(); });
	if (!found || state?.phase !== "idle") return;
	if (JSON.stringify(found) !== JSON.stringify(setup.sources)) {
		setup.sources = found;
		setup.source_fallback = null;
		syncSetup();
	}
	if (!silent) {
		const d = found.displays?.length || 0;
		const w = found.windows?.length || 0;
		toast({ text: "Sources refreshed", detail: `${d} display${d === 1 ? "" : "s"}, ${w} window${w === 1 ? "" : "s"}` });
	}
}

window.addEventListener("focus", () => refreshSources({ silent: true }));

document.addEventListener("keydown", (e) => {
	if (modal.classList.contains("open")) return;
	if (e.key === "Escape" && open) {
		e.preventDefault();
		return closeOpen({ returnFocus: true });
	}
	if (open === "cadence" && e.target.id === "cad-secs" && ["Enter", "ArrowUp", "ArrowDown"].includes(e.key)) {
		e.preventDefault();
		return e.key === "Enter" ? closeOpen({ returnFocus: true }) : stepCustom(e.target, e.key);
	}
	if (!open && (e.key === "ArrowDown" || e.key === "ArrowUp") && e.target.closest?.("#win-card")) {
		e.preventDefault();
		return openPanel("windows");
	}
	const list = open === "windows" && e.target.closest?.(".source-list");
	if (!list) return;
	const rows = [...list.children];
	const i = rows.indexOf(e.target.closest('[role="option"]'));
	const next = { ArrowDown: rows[Math.min(i + 1, rows.length - 1)], ArrowUp: rows[Math.max(i - 1, 0)], Home: rows[0], End: rows.at(-1) }[e.key];
	if (!next) return;
	e.preventDefault();
	focusRow(next);
});

document.addEventListener("input", (e) => { if (e.target.id === "cad-secs") typeCustom(e.target); });

/** Moving focus out of the window list, the cadence field or the library closes it, so nothing open strands focus. */
document.addEventListener("focusout", (e) => {
	const to = e.relatedTarget;
	if (!to) return;
	if (open === "cadence" && !to.closest(CADENCE_SLOT)) closeOpen();
	if (open === "windows" && e.target.closest?.(".win-slot") && !to.closest(".win-slot")) closeOpen();
	if (open === "library" && e.target.closest?.("#library-drawer") && !to.closest("#library-drawer") && !to.closest(OPENER.library)) closeOpen();
});

document.addEventListener("click", async (e) => {
	const t = e.target;
	if (open === "windows" && !t.closest(".win-slot")) closeOpen();
	if (open === "cadence" && !t.closest(CADENCE_SLOT)) closeOpen();
	if (open === "library" && !t.closest("#library-drawer") && !t.closest(OPENER.library) && !t.closest("#modal")) closeOpen();
	const lib = t.closest(".rec-item");
	if (lib) {
		closeOpen();
		return call("open_bundle", { path: lib.dataset.path });
	}
	const mode = t.closest("[data-mode]");
	if (mode && setup) {
		const m = mode.dataset.mode;
		if (m === setup.settings.mode) return;
		setup.settings = { ...setup.settings, mode: m, system_audio: m === "meeting", live: m === "meeting" };
		syncSetup();
		return call("set_settings", { settings: setup.settings });
	}
	const pickDisp = t.closest("[data-pick-display]");
	if (pickDisp && setup) {
		const d = (setup.sources?.displays || []).find((x) => x.id === pickDisp.dataset.pickDisplay);
		if (d?.id) return saveSource({ kind: "display", id: d.id, name: d.name });
		return;
	}
	const pickWin = t.closest("[data-pick-window]");
	if (pickWin && setup) {
		const w = (setup.sources?.windows || []).find((x) => x.id === pickWin.dataset.pickWindow);
		if (w?.id) return saveSource({ kind: "window", id: w.id, app: w.app, title: w.title });
		return;
	}
	const pick = t.closest("[data-setting]");
	if (pick && setup) {
		const k = pick.dataset.setting;
		setup.settings = { ...setup.settings, [k]: pick.dataset.value ?? !setup.settings[k] };
		syncSetup();
		return call("set_settings", { settings: setup.settings });
	}
	const win = t.closest("[data-win]");
	if (win) {
		const w = window.__TAURI__?.window?.getCurrentWindow?.();
		if (!w) return;
		if (win.dataset.win === "minimize") w.minimize();
		else if (win.dataset.win === "maximize") w.toggleMaximize();
		else w.close();
		return;
	}
	const privacy = t.closest("[data-privacy]");
	if (privacy) return call("open_privacy", { pane: privacy.dataset.privacy });
	const act = t.closest("[data-act]")?.dataset.act;
	if (!act || t.closest("#modal")) return;
	if (act === "toggle-windows") return open === "windows" ? closeOpen({ returnFocus: true }) : openPanel("windows");
	if (act === "custom-cadence") {
		if (open === "cadence") return closeOpen({ returnFocus: true });
		saveCadence(customSecs);
		return openPanel("cadence");
	}
	if (act === "toggle-library") return open === "library" ? closeOpen({ returnFocus: true }) : openPanel("library");
	if (act === "close-library") return closeOpen({ returnFocus: true });
	if (act === "expand-preview") return open === "preview" ? closeOpen({ returnFocus: true }) : openPanel("preview");
	if (act === "refresh-sources") return refreshSources();
	if (act === "request-access" || act === "check-access") {
		if (act === "request-access") await call("request_permissions");
		setup = await invoke("get_setup");
		shown = null;
		return render();
	}
	if (act === "import") importDialog();
	else if (act === "start") call("start_recording");
	else if (act === "stop") call("stop_recording");
	else if (act === "pause") call("toggle_pause");
	else if (act === "retry") call("retry");
	else if (act === "idle") {
		setup = await invoke("get_setup").catch(() => setup);
		call("go_idle");
	}
});

for (const [sel, name] of [[".lib-ic", "library"], [".imp-ic", "import"], [".dir-ic", "folder"], ['[data-act="close-library"]', "close"],
	['[data-win="minimize"]', "minimize"], ['[data-win="maximize"]', "maximize"], ['[data-win="close"]', "close"]]) {
	document.querySelector(sel).innerHTML = icon(name);
}

listen("state", apply);
listen("toast", toast);
listen("library", refreshLibrary);
setup = await invoke("get_setup");
await refreshLibrary();
apply(await invoke("get_state"));
