import { updateLogo, invoke, listen, fileUrl, fmtTime, esc } from "./api.js";
import { renderReview } from "./review.js";
import { icon } from "./icons.js";
import { findWindow, windowLabel } from "./sources.js";

const main = document.getElementById("main");
const modal = document.getElementById("modal");
const drawer = document.getElementById("library-drawer");
let state = null;
let setup = null;
let library = [];
let shown = "";
/**
 * What is open over the setup screen: null, "windows" (the window list), "library" (the drawer) or "preview" (the
 * enlarged preview). Opening one closes the others. Browsing the window list saves nothing until a row is picked.
 */
let open = null;
const OPENER = { windows: "#win-card", library: '[data-act="toggle-library"]', preview: '[data-act="expand-preview"]' };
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
/** How closely processing looks for changed screens, by the cadence that settings save. */
const DETAIL = {
	balanced: { label: "Full", about: "A screenshot of each screen you stop on.", title: "Looks for a changed screen every 0.5 s." },
	lite: { label: "Light", about: "Fewer screenshots for your agent to read.", title: "Looks for a changed screen every 2 s, so it skips the ones you leave quickly." },
};
/** The settings file can hold "heavy" or seconds too. Neither choice is pressed then, and the rail says what is saved. */
function detailOf(cadence) {
	if (DETAIL[cadence]) return { ...DETAIL[cadence], summary: `${DETAIL[cadence].label} detail` };
	const secs = cadence === "heavy" ? "0.25" : cadence;
	return { about: `Checks every ${secs} s, up to ${Number(secs) < 0.5 ? 40 : 20} screenshots.`, summary: `Custom detail, every ${secs} s` };
}
/** The countdown before a recording starts, as settings save it in seconds. */
const COUNTDOWN = [[3, "3 s"], [2, "2 s"], [1, "1 s"], [0, "Off"]];
const COUNTDOWN_TITLE = "Countdown before recording starts, so you can switch to the app first. Off starts at once.";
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

/** A display or window as the thing that records: its name, its screen area and its size in pixels. */
const asTarget = (kind, s) => ({
	kind, id: s.id, name: kind === "window" ? windowLabel(s) : s.name,
	area: [s.x ?? 0, s.y ?? 0, s.width || s.pixel_width, s.height || s.pixel_height], pw: s.pixel_width, ph: s.pixel_height,
});
const stillKey = (t) => `${t.kind}:${t.id}`;
/** What the backend needs to grab a source besides its area: macOS captures a display or window by its id, X11 only an area. */
const stillSource = (t) => ({ kind: t.kind, id: String(t.id) });

/**
 * The saved choice and what records right now. `name` is the saved choice, even when it is gone, so the user
 * knows what comes back. `target` is what would record: the saved source, the window found again after its app
 * restarted, or the main display in its place. `note` says how a saved window was found when its id is gone.
 */
function resolveUiSource() {
	const sel = setup?.settings?.source || { kind: "display" };
	const displays = setup?.sources?.displays || [];
	const windows = setup?.sources?.windows || [];
	const base = setup?.display;
	const mainDisp = displays.find((d) => d.main) || displays[0]
		|| { id: base?.id || "", name: base?.name || "No display", main: true, pixel_width: base?.source?.width || 0, pixel_height: base?.source?.height || 0 };
	if (sel.kind === "window") {
		const { window: hit, why } = findWindow(windows, sel);
		const note = why?.(mainDisp.name) ?? "";
		if (hit) return { kind: "window", id: hit.id, name: windowLabel(hit), missing: false, note, target: asTarget("window", hit) };
		const name = sel.app || sel.title ? windowLabel(sel) : "Closed window";
		return { kind: "window", id: sel.id || "", name, missing: true, note, target: asTarget("display", mainDisp) };
	}
	const hit = sel.id ? displays.find((d) => d.id === sel.id) : mainDisp;
	if (hit) return { kind: "display", id: hit.id, name: hit.name, missing: false, target: asTarget("display", hit) };
	return { kind: "display", id: sel.id, name: sel.name || `Display ${sel.id}`, missing: true, target: asTarget("display", mainDisp) };
}

/** The sentence that says the saved source is gone, or was found again, and what records. The backend's wording wins while it is current. */
function fallbackText(active) {
	if (!active.missing && !active.note) return "";
	return setup.source_fallback || active.note || `Display "${active.name}" is no longer connected; recording ${active.target.name} instead.`;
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

/**
 * The microphone that records, by the backend's rule (`mics::resolve`): the saved one while it is connected, else the
 * system default. `name` is the saved one even when it is gone, so the user knows what comes back.
 */
function resolveUiMic() {
	const saved = setup?.settings?.mic;
	const fallback = setup?.mic?.default || setup?.mic?.device || "Default microphone";
	if (!saved) return { name: fallback, missing: false };
	const hit = (setup.mic?.devices || []).find((d) => d.id === saved.id);
	if (hit) return { name: hit.name, missing: false };
	const said = setup.mic?.fallback || `The microphone "${saved.name}" is not connected, so the system default records: ${fallback}.`;
	return { name: saved.name, missing: true, said };
}

function railRows(s) {
	const mic = resolveUiMic();
	const row = (ic, name, sub, end, title) => `<div class="rrow" title="${esc(title)}">${icon(ic)}<div class="rt"><div class="rn">${name}</div><div class="rs" title="${sub}">${sub}</div></div>${end}</div>`;
	const sw = (k, label, on = !!s[k]) => `<button class="toggle ${on ? "on" : ""}" data-setting="${k}" role="switch" aria-label="${label}" aria-checked="${on}"></button>`;
	// Settings saved before steps existed have no such key, and the backend reads that as on.
	const steps = s.steps !== false;
	return row("mic", "Mic", esc(mic.missing ? `Not connected: ${mic.name}` : mic.name), `<button class="rbtn sm" data-act="mics">Change</button>`, mic.missing ? mic.said : `Every recording includes the microphone: ${mic.name}.`)
		+ row("speaker", "System audio", s.system_audio ? esc(setup.system?.device || "Default output") : "Off", sw("system_audio", "System audio"), "What your computer plays, such as the other side of a call.")
		+ row("transcript", "Live transcript", "On this device", sw("live", "Live transcript"), "A transcript is always made on this device after you stop. Live also shows it on screen while you record.")
		+ (s.live ? `<div class="seg sub" role="group" aria-label="Live transcript layout">${[["side", "Side panel"], ["caption", "Caption bar"]].map(([id, label]) =>
			`<button data-setting="overlay_layout" data-value="${id}" aria-pressed="${s.overlay_layout === id}">${label}</button>`).join("")}</div>` : "")
		+ modelRow()
		+ row("pointer", "Clicks and apps", steps ? "Recorded" : "Off", sw("steps", "Clicks and apps", steps), "Notes the app in front, its window title and where you click, as steps the agent can follow. Keys you type are never recorded.");
}

/** The Shortcuts button in the app bar lists them in its tooltip and turns red when one does not work. */
function syncShortcutsButton() {
	const button = document.querySelector('.appbar [data-act="shortcuts"]');
	const list = setup?.shortcuts || [];
	const broken = list.filter((s) => s.error);
	button.classList.toggle("bad", broken.length > 0);
	button.title = (broken.length ? `Not working: ${broken.map((s) => s.label).join(", ")}\n` : "")
		+ list.map((s) => `${s.label}: ${s.text}`).join("\n");
}

let recorder = null;
let held = Promise.resolve();
/** In order, so a quick stop and start cannot leave the shortcuts switched off. */
const holdShortcuts = (on) => { held = held.then(() => invoke("hold_shortcuts", { held: on })).catch(console.error); };

/** Fills `input` with the next combination pressed. The global shortcuts are off meanwhile, so one in use can be pressed too. */
function recordInto(input) {
	const before = input.value;
	const mac = document.documentElement.dataset.os === "macos";
	const mods = [["ctrlKey", "⌃", "Ctrl"], ["altKey", "⌥", "Alt"], ["shiftKey", "⇧", "Shift"], ["metaKey", "⌘", "Super"]];
	const button = input.parentElement.querySelector("[data-record]");
	let superDown = false;
	const stop = (text = before) => {
		recorder = null;
		input.value = text;
		input.readOnly = false;
		input.removeAttribute("aria-invalid");
		button.setAttribute("aria-pressed", "false");
		input.removeEventListener("blur", cancel);
		for (const type of ["keydown", "keyup"]) window.removeEventListener(type, onKey, true);
		holdShortcuts(false);
	};
	const cancel = () => stop();
	const onKey = (e) => {
		e.preventDefault();
		e.stopPropagation();
		// WebKitGTK leaves metaKey false while Super is down.
		if (/^(Meta|OS)/.test(e.code)) superDown = e.type === "keydown";
		const names = mods.filter(([flag]) => e[flag] || (flag === "metaKey" && superDown)).map(([, symbol, name]) => mac ? symbol : name);
		const join = (parts) => parts.join(mac ? "" : "+");
		if (e.type === "keyup" || /^(Control|Alt|Shift|Meta|OS)/.test(e.code)) { input.value = names.length ? join([...names, "…"]) : ""; return; }
		if (e.code === "Escape" && !names.length) return cancel();
		// X11 registers the letter a key types, macOS the position of the key.
		const key = !mac && /^[a-z]$/i.test(e.key) ? e.key.toUpperCase() : e.code.replace(/^(Key|Digit|Arrow)/, "");
		stop(join([...names, key]));
	};
	recorder = { input, cancel };
	input.value = "";
	input.readOnly = true;
	input.focus();
	button.setAttribute("aria-pressed", "true");
	input.addEventListener("blur", cancel);
	for (const type of ["keydown", "keyup"]) window.addEventListener(type, onKey, true);
	holdShortcuts(true);
}

function shortcutsDialog() {
	const rows = setup.shortcuts.map((s) => `<div class="keyrow"><label for="key-${s.action}">${esc(s.label)}</label>
		<input class="rfield" id="key-${s.action}" name="${s.action}" value="${esc(s.text)}" placeholder="Press keys, Esc to cancel" autocomplete="off" spellcheck="false" ${s.error ? `aria-invalid="true" title="${esc(s.error)}"` : ""}>
		<button class="rbtn" data-record aria-pressed="false">Record</button></div>`).join("");
	const broken = setup.shortcuts.filter((s) => s.error).map((s) => `${s.label}: ${s.error}`).join(" ");
	openDialog({
		title: "showtell · shortcuts",
		body: `Click Record and press the keys, or type them. These work from any app.${rows}<button class="rbtn reset" data-reset>Reset to defaults</button>`,
		actions: [{ act: "cancel", label: "Cancel" }, { act: "save", label: "Save", def: true }],
		onAction: async (_, shortcuts) => {
			await invoke("set_shortcuts", { shortcuts }).catch((err) => {
				const input = document.getElementById(`key-${err?.action}`);
				if (!input) throw err;
				input.setAttribute("aria-invalid", "true");
				throw `${setup.shortcuts.find((s) => s.action === err.action).label}: ${err.message}`;
			});
		},
	});
	if (broken) modal.querySelector(".rfail").textContent = broken;
	const body = modal.querySelector(".body");
	// Keeps the focus in the field, because losing it stops the recorder.
	body.onmousedown = (e) => { if (e.target.closest("[data-record]")) e.preventDefault(); };
	body.onclick = (e) => {
		const input = e.target.closest("[data-record]")?.parentElement.querySelector("input");
		const again = recorder?.input === input;
		if (input || e.target.closest("[data-reset]")) recorder?.cancel();
		if (input && !again) recordInto(input);
		if (e.target.closest("[data-reset]")) for (const s of setup.shortcuts) document.getElementById(`key-${s.action}`).value = s.default;
	};
}

const SCOPE = { english: "English only", multilingual: "Multilingual" };
const STATUS = { ready: "On this computer", download: "Downloads on first use", missing: "File is missing" };
const sizeText = (bytes) => (bytes == null ? "" : bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1)} GB` : `${Math.round(bytes / 1e6)} MB`);
const chosenModel = () => setup?.models?.models.find((m) => m.selected);

/** The speech model in the rail: which one transcribes, and a button to change it or add another. */
function modelRow() {
	const m = chosenModel();
	if (!m) return "";
	const over = setup.models.override;
	const sub = over ? `SHOWTELL_MODEL: ${over}` : `${SCOPE[m.scope]} · ${m.name}`;
	const title = over ? `SHOWTELL_MODEL names the file that transcribes, whatever is chosen here: ${over}` : `${m.name}. ${SCOPE[m.scope]}. ${STATUS[m.status]}${m.size_bytes ? ` (${sizeText(m.size_bytes)})` : ""}.`;
	return `<div class="rrow" title="${esc(title)}">${icon("model")}<div class="rt"><div class="rn">Speech model</div><div class="rs" title="${esc(sub)}">${esc(sub)}</div></div><button class="rbtn sm" data-act="models">Change</button></div>`;
}

/** The microphones: the system default, then each one connected, and the saved one when it is gone. A click chooses one. */
function micsDialog() {
	const close = () => { modal.classList.remove("open"); modal.innerHTML = ""; document.querySelector('[data-act="mics"]')?.focus(); };
	const render = () => {
		const saved = setup.settings.mic;
		const devices = setup.mic?.devices || [];
		const row = (id, name, meta, tags = "", gone = false) => `<button class="mrow" role="radio" aria-checked="${(saved?.id ?? "") === id}" data-mic="${esc(id)}" ${gone ? "disabled" : ""}>
			<span class="radio"></span><span class="mt"><span class="mn"><span class="nm">${esc(name)}</span>${tags}</span>${meta ? `<span class="ms">${esc(meta)}</span>` : ""}</span></button>`;
		const rows = [row("", "System default", `Now ${setup.mic?.default || setup.mic?.device || "the default input"}`),
			...devices.map((d) => row(d.id, d.name, "")),
			...(saved && !devices.some((d) => d.id === saved.id) ? [row(saved.id, saved.name, "The system default records in its place.", `<span class="tag amber">Not connected</span>`, true)] : [])];
		modal.innerHTML = `<div class="retro models mics"><div class="titlebar"><span>showtell · microphone</span><span class="grow"></span><span class="ctl"><i data-mact="done"></i></span></div>
			<div class="body"><p class="mhead">Every recording includes this microphone. One that is not connected when a recording starts gives way to the system default.</p>
			<div class="mlist" role="radiogroup" aria-label="Microphone">${rows.join("")}</div>
			${devices.length ? "" : `<p class="mnote">No other microphones were found.</p>`}<p class="rfail" role="alert"></p></div>
			<div class="actions"><span class="grow"></span><button class="rbtn def" data-mact="done">Done</button></div></div>`;
		modal.classList.add("open");
		(modal.querySelector('.mrow[aria-checked="true"]:not([disabled])') ?? modal.querySelector(".mrow"))?.focus();
	};
	render();
	modal.onclick = async (e) => {
		const pick = e.target.closest("[data-mic]");
		if (pick && !pick.disabled && pick.getAttribute("aria-checked") !== "true") {
			const d = (setup.mic?.devices || []).find((x) => x.id === pick.dataset.mic);
			setup.settings = { ...setup.settings, mic: d ? { id: d.id, name: d.name } : null };
			setup.mic = { ...setup.mic, fallback: null };
			render();
			syncSetup();
			await call("set_settings", { settings: setup.settings });
		} else if (e.target.closest('[data-mact="done"]')) close();
	};
	modal.onkeydown = (e) => { if (e.key === "Escape") close(); };
	// Microphones come and go, so the list is asked for again.
	invoke("get_setup").then((fresh) => {
		if (!modal.querySelector(".mics") || JSON.stringify(fresh.mic.devices) === JSON.stringify(setup.mic?.devices)) return;
		setup.mic = fresh.mic;
		render();
		syncSetup();
	}).catch(() => {});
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
	const said = fallbackText(active);
	setHTML(warn, said ? `${icon("warn")}<span>${esc(said)}</span>` : "");
	warn.hidden = !said;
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
	const detail = detailOf(s.screenshot_cadence);
	for (const b of root.querySelectorAll("#detail-seg button")) b.setAttribute("aria-pressed", String(b.dataset.value === s.screenshot_cadence));
	setHTML(root.querySelector("#detail-about"), esc(detail.about));
	root.querySelector("#countdown").value = String(s.countdown_s ?? 3);
	setHTML(root.querySelector("#res-seg"), resolutions.map((r) =>
		`<button data-setting="resolution" data-value="${r.id}" aria-pressed="${r.id === s.resolution}" title="${size(r.width, r.height)}">${RESOLUTION[r.id]}</button>`).join(""));
	const parts = (...xs) => xs.map((x) => `<span>${esc(x)}</span>`).join(" · ");
	setHTML(root.querySelector("#summary"), `<div>${parts(active.target.name, size(out.width, out.height), `${setup.display.fps} fps`)}</div>`
		+ `<div>${parts(s.system_audio ? "Mic + system audio" : "Mic", s.live ? "live transcript" : "transcript after stop")}</div>`
		+ `<div>${parts(detail.summary)}</div>`);

	if (focused && !focused.isConnected) {
		const again = key && root.querySelector(key);
		if (again && !again.closest("[hidden]")) again.focus();
		else if (open === "windows" && focusInPop) focusFirstRow(pop);
	}
	fitCards();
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

window.addEventListener("resize", fitCards);
document.fonts.addEventListener("loadingdone", fitCards);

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
	const jobs = [{ key: stillKey(live), source: stillSource(live), area: live.area, max: liveEdge(live), every: PREVIEW_EVERY.live }];
	if (main.querySelector(".sources.tight")) return jobs;
	for (const d of setup.sources?.displays || []) {
		const t = asTarget("display", d);
		if (stillKey(t) !== jobs[0].key) jobs.push({ key: stillKey(t), source: stillSource(t), area: t.area, max: 240, every: PREVIEW_EVERY.card });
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
	invoke("preview_source", { area: job.area, maxEdge: job.max, known: s.tag, source: job.source })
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
			(modal.querySelector('input[aria-invalid="true"]') ?? modal.querySelector("input"))?.select();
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

/** The model list and the add form share the modal. `draft` keeps what was typed when the form goes back and forth. */
function modelsDialog(view = "list", { draft = { scope: "english" }, added = null } = {}) {
	const close = () => { modal.classList.remove("open"); modal.innerHTML = ""; document.querySelector('[data-act="models"]')?.focus(); };
	const row = (m) => {
		const meta = [m.builtin ? sizeText(m.size_bytes) : m.languages, m.builtin ? m.license : sizeText(m.size_bytes), STATUS[m.status]].filter(Boolean).join(" · ");
		const tags = `<span class="tag ${m.scope === "english" ? "" : "mint"}">${SCOPE[m.scope]}</span>${m.builtin ? "" : `<span class="tag">Yours</span>`}${m.default ? `<span class="tag">Default</span>` : ""}`;
		return `<div class="mwrap"><button class="mrow" role="radio" aria-checked="${m.selected}" data-model="${esc(m.id)}" ${m.status === "missing" ? "disabled" : ""} title="${esc(m.origin)}">
			<span class="radio"></span><span class="mt"><span class="mn"><span class="nm">${esc(m.name)}</span>${tags}</span><span class="ms">${esc(meta)}</span></span></button>
			${m.builtin ? "" : `<button class="rbtn sm quiet" data-mact="remove" data-id="${esc(m.id)}" aria-label="Remove ${esc(m.name)}">Remove</button>`}</div>`;
	};
	const over = setup.models.override;
	const list = () => `<p class="mhead">Transcription runs on this device. The model is downloaded once, the first time it is needed.</p>
		<div class="mlist" role="radiogroup" aria-label="Speech model">${setup.models.models.map(row).join("")}</div>
		${over ? `<p class="mnote">SHOWTELL_MODEL is set, so ${esc(over)} transcribes until it is unset.</p>` : ""}
		<p class="rfail" role="alert"></p>`;
	const form = () => `<div class="mform"><p class="mhead">Add a dictation model that transcribe.cpp can load: a GGUF file that gives word times, such as a Parakeet model.</p>
		<label class="rlabel">Name<input class="rfield" name="label" placeholder="My German model" maxlength="60" required value="${esc(draft.label || "")}"></label>
		<label class="rlabel">File on this computer, or https:// download<input class="rfield" name="source" placeholder="/Users/you/models/german.gguf" required value="${esc(draft.source || "")}"></label>
		<div class="rlabel">Language<div class="seg" role="group" aria-label="Language">${Object.entries(SCOPE).map(([id, label]) =>
			`<button data-lang="${id}" aria-pressed="${draft.scope === id}">${label}</button>`).join("")}</div></div>
		<label class="rlabel">Note <span class="faint">(optional)</span><input class="rfield" name="note" placeholder="German only" maxlength="120" value="${esc(draft.note || "")}"></label>
		<details><summary>Check a download</summary><label class="rlabel">SHA-256<input class="rfield" name="sha256" placeholder="64 hexadecimal digits" value="${esc(draft.sha256 || "")}"></label></details>
		<p class="rfail" role="alert"></p></div>`;
	const actions = view === "list"
		? `<button class="rbtn" data-mact="add">Add model…</button><span class="grow"></span><button class="rbtn def" data-mact="done">Done</button>`
		: `<span class="grow"></span><button class="rbtn" data-mact="back">Back</button><button class="rbtn def" data-mact="save">Add model</button>`;
	modal.innerHTML = `<div class="retro models"><div class="titlebar"><span>showtell · speech model</span><span class="grow"></span><span class="ctl"><i data-mact="done"></i></span></div>
		<div class="body">${view === "list" ? list() : form()}</div><div class="actions">${actions}</div></div>`;
	modal.classList.add("open");
	if (added) modal.querySelector(`[data-model="${CSS.escape(added)}"]`)?.scrollIntoView({ block: "nearest" });
	(modal.querySelector('.mrow[aria-checked="true"]') ?? modal.querySelector("input") ?? modal.querySelector(".def"))?.focus();

	const fail = (err) => { modal.querySelector(".rfail").textContent = String(err); };
	const take = (res) => {
		setup.models = res;
		setup.transcriber = { ...setup.transcriber, model: res.transcribes_with };
		renderChrome();
		syncSetup();
	};
	const typed = () => ({ ...draft, ...Object.fromEntries([...modal.querySelectorAll("input[name]")].map((i) => [i.name, i.value.trim()])) });
	let working = false;
	modal.onclick = async (e) => {
		if (working) return;
		const t = e.target;
		const lang = t.closest("[data-lang]");
		if (lang) return modelsDialog("form", { draft: { ...typed(), scope: lang.dataset.lang } });
		const pick = t.closest("[data-model]");
		const act = t.closest("[data-mact]")?.dataset.mact;
		if (pick && !pick.disabled) {
			if (pick.getAttribute("aria-checked") === "true") return;
			working = true;
			try { take(await invoke("set_model", { id: pick.dataset.model })); modelsDialog("list"); } catch (err) { working = false; fail(err); }
		} else if (act === "done") close();
		else if (act === "add") modelsDialog("form");
		else if (act === "back") modelsDialog("list", { draft });
		else if (act === "remove") {
			working = true;
			try { take(await invoke("remove_model", { id: t.closest("[data-id]").dataset.id })); modelsDialog("list"); } catch (err) { working = false; fail(err); }
		} else if (act === "save") {
			const d = typed();
			const blank = [...modal.querySelectorAll("input[required]")].find((i) => !i.value.trim());
			if (blank) { blank.setAttribute("aria-invalid", "true"); return blank.focus(); }
			working = true;
			for (const b of modal.querySelectorAll("button")) b.disabled = true;
			const before = new Set(setup.models.models.map((m) => m.id));
			try {
				const res = await invoke("add_model", { model: { label: d.label, source: d.source, scope: d.scope, note: d.note || null, sha256: d.sha256 || null } });
				take(res);
				const made = res.models.find((m) => !before.has(m.id));
				toast({ text: "Model added", detail: made ? made.name : d.label });
				modelsDialog("list", { added: made?.id });
			} catch (err) {
				working = false;
				for (const b of modal.querySelectorAll("button")) b.disabled = false;
				draft = d;
				fail(err);
			}
		}
	};
	modal.onkeydown = (e) => {
		if (working) return;
		if (e.key === "Escape") close();
		else if (e.key === "Enter" && view === "form" && e.target.matches("input")) modal.querySelector('[data-mact="save"]').click();
	};
	modal.oninput = (e) => {
		e.target.removeAttribute?.("aria-invalid");
		const failed = modal.querySelector(".rfail");
		if (failed) failed.textContent = "";
	};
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
	engine.innerHTML = `${icon("shield")}<span>On device</span>${state.transcriber === "loading" ? `<span class="wait">· loading transcriber</span>` : ""}`;
	engine.title = `Recording and transcription stay on this device. ${TRANSCRIBER[state.transcriber]}: ${t.model} · ${t.backend}`;
	document.getElementById("lib-dir").textContent = setup.library_dir.replace(/^\/home\/[^/]+/, "~");
	document.getElementById("lib-dir").title = setup.library_dir;
	document.getElementById("lib-free").textContent = `${Math.round(setup.free_gb)} GB free`;
}

/** Where the speech model is. It loads when a recording starts and leaves memory two minutes after its last use. */
const TRANSCRIBER = {
	unloaded: "The transcriber loads when you start recording",
	loading: "Transcriber loading",
	loaded: "Transcriber in memory until two minutes after its last use",
};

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
			<div class="opt" id="detail-opt">
				<div class="label">Detail</div>
				<div class="seg" id="detail-seg" role="group" aria-label="Detail" aria-describedby="detail-about">${Object.entries(DETAIL).map(([id, d]) =>
					`<button data-setting="screenshot_cadence" data-value="${id}" title="${d.title}">${d.label}</button>`).join("")}</div>
				<p class="detail-about" id="detail-about"></p>
			</div>
			<div class="opt" id="res-opt"><div class="label">Resolution</div><div class="seg dark" id="res-seg" role="group" aria-label="Resolution"></div></div>
			<div class="start-row">
				<button class="btn rec start" data-act="start"><span class="start-main"><span class="dot"></span>Start recording</span><span class="keys" title="Starts and stops recording from any app">${kbds(shortcut("toggle"))}</span></button>
				<label class="countdown" title="${COUNTDOWN_TITLE}">${icon("timer")}<select id="countdown" aria-label="Countdown before recording">${COUNTDOWN.map(([secs, label]) => `<option value="${secs}">${label}</option>`).join("")}</select>${icon("chevron", "chev")}</label>
			</div>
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
	const refresh = state?.transcriber !== next.transcriber;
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

/** Moving focus out of the window list or the library closes it, so nothing open strands focus. */
document.addEventListener("focusout", (e) => {
	const to = e.relatedTarget;
	if (!to) return;
	if (open === "windows" && e.target.closest?.(".win-slot") && !to.closest(".win-slot")) closeOpen();
	if (open === "library" && e.target.closest?.("#library-drawer") && !to.closest("#library-drawer") && !to.closest(OPENER.library)) closeOpen();
});

document.addEventListener("change", (e) => {
	if (e.target.id !== "countdown" || !setup) return;
	setup.settings = { ...setup.settings, countdown_s: Number(e.target.value) };
	syncSetup();
	call("set_settings", { settings: setup.settings });
});

document.addEventListener("click", async (e) => {
	const t = e.target;
	if (open === "windows" && !t.closest(".win-slot")) closeOpen();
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
		// A switch flips what it shows, so one whose setting is missing but shown on turns off.
		setup.settings = { ...setup.settings, [k]: pick.dataset.value ?? pick.getAttribute("aria-checked") !== "true" };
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
	if (act === "models") return modelsDialog();
	if (act === "mics") return micsDialog();
	if (act === "shortcuts") return shortcutsDialog();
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

for (const [sel, name] of [[".lib-ic", "library"], [".keys-ic", "keyboard"], [".imp-ic", "import"], [".dir-ic", "folder"], ['[data-act="close-library"]', "close"],
	['[data-win="minimize"]', "minimize"], ['[data-win="maximize"]', "maximize"], ['[data-win="close"]', "close"]]) {
	document.querySelector(sel).innerHTML = icon(name);
}

listen("state", apply);
listen("toast", toast);
listen("library", refreshLibrary);
// The backend saves a window it found again under its new id.
listen("settings", (settings) => {
	if (!setup) return;
	setup.settings = settings;
	setup.source_fallback = null;
	syncSetup();
});
listen("shortcuts", (list) => {
	if (!setup) return;
	setup.shortcuts = list;
	syncShortcutsButton();
	if (state?.phase === "review") return;
	shown = "";
	render();
});
setup = await invoke("get_setup");
syncShortcutsButton();
await refreshLibrary();
apply(await invoke("get_state"));
