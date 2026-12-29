import { findWindow, windowLabel } from "./sources.js";

const params = new URLSearchParams(location.search);
const BUNDLE = "/home/kaito/Recordings/showtell/2026-12-16_2231_checkout-sync.showtell";

const transcript = {
	schema: "showtell.transcript/v1",
	language: "en",
	granularity: "word",
	speakers: [
		{ id: "you", label: "You", source: "mic" },
		{ id: "priya", label: "Priya", source: "import" },
		{ id: "sam", label: "Sam", source: "import" },
	],
	tracks: [
		{ id: "mic", origin: "on_device", audio: "audio/mic.wav", engine: "transcribe.cpp 0.6.0", model: "parakeet-tdt-0.6b-v3" },
		{ id: "system", origin: "on_device", audio: "audio/system.wav", engine: "transcribe.cpp 0.6.0", model: "parakeet-tdt-0.6b-v3" },
		{ id: "import", origin: "import", file: "imports/zoom-transcript.vtt", used_for: "speakers" },
	],
	segments: [
		{ start_ms: 600, end_ms: 3200, track: "mic", speaker: "you", text: "Priya, can you share checkout on staging? I want the agent to see it." },
		{ start_ms: 3400, end_ms: 5600, track: "system", speaker: "priya", text: "Okay, sharing staging now, narrowed to tablet width." },
		{ start_ms: 5800, end_ms: 9100, track: "system", speaker: "priya", text: "So on anything under 768 pixels the login button slides under the search field." },
		{ start_ms: 9300, end_ms: 11600, track: "mic", speaker: "you", text: "Right, I see it. Let me mark that for the agent." },
		{ start_ms: 11900, end_ms: 14800, track: "system", speaker: "sam", text: "And the coupon field loses focus every time the total refreshes." },
		{ start_ms: 15000, end_ms: 17200, track: "mic", speaker: "you", text: "Okay, that's two. I'll box the coupon one as well." },
		{ start_ms: 17500, end_ms: 20700, track: "system", speaker: "sam", text: "Can the agent also check the mobile breakpoints before we ship?" },
	],
	words: [],
};

const manifest = {
	schema: "showtell.bundle/v1",
	id: "2026-12-16_2231_checkout-sync",
	title: "Checkout sync with Priya and Sam",
	created_at: "2026-12-16T22:31:04+11:00",
	duration_ms: 21150,
	mode: "meeting",
	recorder: { version: "0.1.0", os: "linux", capture: "x11-ffmpeg" },
	video: { file: "video.mp4", width: 1920, height: 1200, fps: 30, overlay: "burned", subtitles: "mov_text" },
	audio: { tracks: [
		{ id: "mic", file: "audio/mic.wav", device: "USB Audio", sample_rate: 16000, channels: 1 },
		{ id: "system", file: "audio/system.wav", device: "speakers.monitor", sample_rate: 16000, channels: 1 },
	] },
	transcript: { file: "transcript.json", language: "en", granularity: "word" },
	captions: "captions.vtt",
	imports: [{ file: "imports/zoom-transcript.vtt", format: "vtt-zoom", offset_ms: 1800, matched_words: 2875, confidence: "high" }],
	pauses: [],
	annotations: [
		{ id: "m1", kind: "mark", t: 10200, label: "login overlap", at: [1312, 120] },
		{ id: "a1", kind: "box", t_start: 10600, t_end: 11400, t_cleared: 16000, color: "#FF514D", bbox: [1248, 96, 212, 48] },
		{ id: "a2", kind: "arrow", t_start: 15600, t_end: 16300, t_cleared: null, color: "#FFC53D", bbox: [880, 610, 240, 140], from: [880, 750], to: [1120, 610] },
	],
	frames: [
		{ id: "f01", t: 600, reason: "start", annotations: [], file: "frames/f01.png", words: null },
		{ id: "f02", t: 11400, reason: "mark", annotations: ["m1", "a1"], file: "frames/f02.png", words: null },
		{ id: "f03", t: 16300, reason: "annotation", annotations: ["a2"], file: "frames/f03.png", words: null },
	],
	contact_sheet: "frames/contact-sheet.png",
	readme: "README.md",
};

export const library = [
	{ path: BUNDLE, title: manifest.title, mode: "meeting", duration_ms: 1421000, created_at: "2026-12-16T22:31:04+11:00", thumb: null },
	{ path: "/home/kaito/Recordings/showtell/2026-12-16_1804_login.showtell", title: "Login button overlaps on narrow widths", mode: "walkthrough", duration_ms: 94000, created_at: "2026-12-16T18:04:00+11:00", thumb: `${BUNDLE}/frames/f02.png` },
	{ path: "/home/kaito/Recordings/showtell/2026-12-16_1122_onboarding.showtell", title: "Onboarding copy pass", mode: "walkthrough", duration_ms: 252000, created_at: "2026-12-16T11:22:00+11:00", thumb: null },
	{ path: "/home/kaito/Recordings/showtell/2026-12-15_0930_standup.showtell", title: "Zoom standup, 15 Dec", mode: "import", duration_ms: 1868000, created_at: "2026-12-15T09:30:00+11:00", thumb: null },
	{ path: "/home/kaito/Recordings/showtell/2026-12-14_1540_upload.showtell", title: "Flaky upload progress bar", mode: "walkthrough", duration_ms: 52000, created_at: "2026-12-14T15:40:00+11:00", thumb: `${BUNDLE}/frames/f01.png` },
];
if (params.get("lib") === "empty") library.length = 0;

const settings = {
	mode: params.get("mode") === "meeting" ? "meeting" : "walkthrough",
	system_audio: params.get("mode") === "meeting",
	live: params.get("mode") === "meeting",
	overlay_layout: params.get("layout") === "caption" ? "caption" : "side",
	resolution: params.get("resolution") || "1080p",
	source: { kind: "display" },
	screenshot_cadence: params.get("cadence") || "balanced",
	mic: null,
	steps: true,
	countdown_s: params.has("countdown") ? Number(params.get("countdown")) : 3,
};

/** The microphones as the backend lists them. `?mic=shure` saves one that is connected, `?mic=gone` one that is not. */
const MICS = [
	{ id: "BuiltInMicrophoneDevice", name: "MacBook Pro Microphone" },
	{ id: "AppleUSBAudioEngine:Shure:MV7:1", name: "Shure MV7" },
	{ id: "AppleUSBAudioEngine:Elgato:Wave3:2", name: "Elgato Wave:3" },
];
const DEFAULT_MIC = MICS[0].name;
if (params.get("mic") === "shure") settings.mic = { ...MICS[1] };
if (params.get("mic") === "gone") settings.mic = { id: "AppleUSBAudioEngine:Blue:Yeti:3", name: "Yeti Stereo Microphone" };
/** `mics::resolve`: the saved microphone while it is connected, else the default and the sentence that says so. */
function micJson() {
	const saved = settings.mic;
	const hit = saved && MICS.find((m) => m.id === saved.id);
	const fallback = saved && !hit ? `The microphone "${saved.name}" is not connected, so the system default records: ${DEFAULT_MIC}.` : null;
	return { device: hit ? hit.name : DEFAULT_MIC, default: DEFAULT_MIC, devices: MICS, fallback };
}

/** The backend's rule for a cadence: a name, or 0.2 to 10 seconds, always as a string. Returns it as the backend saves it, or throws. */
function parseCadence(value) {
	if (typeof value !== "string") throw `invalid args \`settings\` for command \`set_settings\`: invalid type: ${JSON.stringify(value)}, expected a string`;
	const text = value.trim().toLowerCase();
	if (["lite", "balanced", "heavy"].includes(text)) return text;
	const number = text.replace(/s$/, "");
	const ms = number.trim() === number && number !== "" ? Math.round(Number(number) * 1000) : NaN;
	if (!(ms >= 200 && ms <= 10000)) throw `invalid args \`settings\` for command \`set_settings\`: unknown cadence "${text}"; use lite, balanced, heavy or 0.2 to 10 seconds`;
	return String(ms / 1000);
}

/** Settings as the backend reads them: the whole object, with a default for a missing size, source, cadence, mic, steps or countdown only. */
function parseSettings({ mode, system_audio, live, overlay_layout, resolution = "1080p", source = { kind: "display" }, screenshot_cadence = "balanced", mic = null, steps = true, countdown_s = 3 }) {
	for (const [name, value] of Object.entries({ mode, system_audio, live, overlay_layout })) {
		if (value === undefined) throw `invalid args \`settings\` for command \`set_settings\`: missing field \`${name}\``;
	}
	if (mic !== null && (typeof mic?.id !== "string" || typeof mic?.name !== "string")) throw "invalid args `settings` for command `set_settings`: mic needs an id and a name";
	if (!Number.isInteger(countdown_s) || countdown_s < 0 || countdown_s > 3) throw `invalid args \`settings\` for command \`set_settings\`: the countdown is 0 to 3 seconds, not ${JSON.stringify(countdown_s)}`;
	return { mode, system_audio, live, overlay_layout, resolution, source, screenshot_cadence: parseCadence(screenshot_cadence), mic, steps, countdown_s };
}

const sources = {
	displays: [
		{ id: "1", name: "Built-in Retina Display", main: true, x: 0, y: 0, width: 1440, height: 900, pixel_width: 2880, pixel_height: 1800 },
		{ id: "2", name: "Studio Display", main: false, x: 1440, y: 0, width: 2560, height: 1440, pixel_width: 5120, pixel_height: 2880 },
	],
	windows: [
		{ id: "4123", app: "Safari", title: "Checkout — Staging", x: 120, y: 80, width: 1200, height: 800, pixel_width: 2400, pixel_height: 1600, pid: 501 },
		{ id: "4188", app: "Visual Studio Code", title: "panel.js — showtell", x: 1520, y: 90, width: 1440, height: 900, pixel_width: 2880, pixel_height: 1800, pid: 502 },
		{ id: "4201", app: "Terminal", title: "zsh — cargo test", x: 300, y: 200, width: 960, height: 640, pixel_width: 960, pixel_height: 640, pid: 503 },
	],
	notes: [],
};

// Scenarios for the checks: ?src= changes what discovery finds, ?sel= saves a source (gonewin and gonedisp are gone,
// d<id> and w<id> are found), ?notes adds discovery notes, ?preview=off, fail or denied makes stills unavailable, ?failarea=x,y,w,h
// makes them fail for one area, as for a monitor that was unplugged after the list was read, ?frozen keeps the screen
// unchanged until the sources change, ?cadence= is the saved cadence, such as heavy or 1.5,
// ?lib=empty starts with no recordings, ?keep saves settings over a reload, as settings.json does, ?frames=40 fills the
// reviewed recording with that many key frames.
const SRC = params.get("src");
if (SRC === "zero") sources.windows = [];
if (SRC === "one") sources.displays = sources.displays.slice(0, 1);
if (SRC === "three") sources.displays = [
	{ id: "1", name: "Retina 16″", main: true, x: 0, y: 0, width: 1440, height: 900, pixel_width: 2880, pixel_height: 1800 },
	{ id: "2", name: "LG 4K", main: false, x: 1440, y: 0, width: 3840, height: 2160, pixel_width: 3840, pixel_height: 2160 },
	{ id: "3", name: "Dell Vertical", main: false, x: 5280, y: 0, width: 1080, height: 1920, pixel_width: 1080, pixel_height: 1920 },
];
if (SRC === "four") sources.displays = ["DP-1", "DP-2", "DP-3", "HDMI-1"].map((id, i) => ({ id, name: id, main: i === 0, x: 1920 * i, y: 0, width: 1920, height: 1080, pixel_width: 1920, pixel_height: 1080 }));
if (SRC === "many") sources.windows = Array.from({ length: 30 }, (_, i) => ({ id: String(5000 + i), app: ["Google Chrome", "Slack", "Finder", "Xcode"][i % 4], title: `Window number ${i + 1}`, x: 0, y: 0, width: 1200, height: 800, pixel_width: 2400, pixel_height: 1600, pid: 600 + i }));
if (SRC === "long") {
	sources.windows = [
		{ id: "7001", app: "Google Chrome Helper (Renderer) Extremely Long Application Name", title: "Pull request #4821: Refactor the capture pipeline so that drawings stay aligned with the recorded window across monitors and Retina scales — GitHub", x: 0, y: 0, width: 1440, height: 900, pixel_width: 2880, pixel_height: 1800, pid: 1 },
		{ id: "7004", app: "Safari", title: `<img src=x onerror="window.pwned=1"> & "quotes"`, x: 0, y: 0, width: 800, height: 600, pixel_width: 800, pixel_height: 600, pid: 4 },
	];
}
if (params.has("keep")) Object.assign(settings, JSON.parse(sessionStorage.getItem("settings")));
// Settings with no steps key, as a build from before steps existed hands them over.
if (params.get("steps") === "unset") delete settings.steps;
if (params.has("notes")) sources.notes = ["Windows cannot be listed because xprop is not installed."];
if (params.get("sel") === "gonewin") settings.source = { kind: "window", id: "99999", app: "Zoom", title: "Zoom Meeting" };
if (params.get("sel") === "gonedisp") settings.source = { kind: "display", id: "42", name: "Dell U2720Q" };
if (params.has("sel") && !params.get("sel").startsWith("gone")) {
	const id = params.get("sel").slice(1), { app, title } = sources.windows.find((w) => w.id === id) ?? {};
	settings.source = params.get("sel").startsWith("w") ? { kind: "window", id, app, title } : { kind: "display", id };
}
// ?nowords is a recording whose mic was not connected and whose transcription failed, and ?gone one whose capture is gone too.
if (params.has("nowords")) {
	manifest.audio.tracks[0].missing = "the microphone \"USB Audio\" is not connected, from 0:00 to 0:12";
	manifest.transcript.error = "the speech model could not be loaded: download parakeet-tdt-0.6b-v2: connection refused";
	transcript.segments = [];
}
/** `readme::gaps`: what the recording lacks and why. */
function gaps() {
	const out = manifest.audio.tracks.filter((t) => t.missing).map((t) => `No ${t.id} audio: ${t.missing}.`);
	if (manifest.transcript.error) out.push(`No transcript: transcription failed (${manifest.transcript.error}). Processing the recording again fills it in.`);
	return out;
}
if (params.has("longsrc")) manifest.source = { kind: "window", id: "7001", name: "Google Chrome — Pull request #4821: Refactor the capture pipeline so that drawings stay aligned with the recorded window across monitors — GitHub", width_px: 2880, height_px: 1800 };

// Half the pictures come from a burst of clicks 250 ms apart, the rest spread to the end, as a Heavy recording can have.
if (params.has("frames")) {
	const n = Number(params.get("frames")), burst = Math.floor(n / 2), end = manifest.duration_ms - 500;
	manifest.screenshot_cadence = { name: "heavy", interval_ms: 250, changes_found: n + 14 };
	manifest.frames = Array.from({ length: n }, (_, i) => {
		const id = `f${String(i + 1).padStart(2, "0")}`;
		const t = i < burst ? 500 + 250 * i : Math.round(500 + 250 * burst + (end - 500 - 250 * burst) * ((i - burst) / (n - burst - 1)));
		return { id, t, reason: i === 0 ? "start" : i === n - 1 ? "end" : "scene_change", annotations: [], file: `frames/${id}.png`, words: null };
	});
}

/** Replaces what the next `list_sources` call finds, as if windows opened or a monitor was unplugged. */
export function setSources(next) {
	Object.assign(sources, structuredClone(next));
	rearranged++;
}

const mainDisplay = () => sources.displays.find((d) => d.main) || sources.displays[0];

/** The backend's sentence for a saved source that cannot be found or was found again, or null. */
function sourceFallback() {
	const sel = settings.source;
	if (sel.kind === "window") return findWindow(sources.windows, sel).why?.(mainDisplay().name) ?? null;
	if (sel.id && !sources.displays.some((d) => d.id === sel.id)) return `Display "${sel.name || sel.id}" is no longer connected; recording ${mainDisplay().name} instead.`;
	return null;
}
function sourceName() {
	const sel = settings.source;
	if (sel.kind === "window") { const w = findWindow(sources.windows, sel).window; return w ? windowLabel(w) : mainDisplay().name; }
	return (sources.displays.find((d) => d.id === sel.id) || mainDisplay()).name;
}

const mac = /Macintosh/.test(navigator.userAgent);
const SYMBOLS = { Ctrl: "⌃", Alt: "⌥", Shift: "⇧", Super: "⌘" };
const LABELS = { toggle: "start/stop", draw: "draw", pause: "pause", mark: "mark", overlay: "transcript", panel: "panel" };
const KEYS = { toggle: "Space", draw: "D", pause: "P", mark: "M", overlay: "T", panel: "A" };
/** One shortcut as the backend shows it. `?taken=panel` starts with that action's shortcut in use by another app. */
function shortcutEntry(action, text) {
	const show = (names) => names.map((k) => (mac && SYMBOLS[k]) || k);
	const join = (keys) => keys.join(mac ? "" : "+");
	const typed = Object.entries(SYMBOLS).reduce((t, [name, symbol]) => t.replace(symbol, `${name}+`), text).split("+");
	return { action, label: LABELS[action], keys: show(typed), text: join(show(typed)), default: join(show(["Ctrl", "Alt", "Shift", KEYS[action]])), error: null };
}
const setup = {
	display: {
		kind: "display", id: "1",
		name: "Built-in Retina Display", width: 1920, height: 1200, fps: 30,
		source: { width: 2880, height: 1800 },
		resolutions: [{ id: "native", width: 2880, height: 1800 }, { id: "1080p", width: 1920, height: 1200 }, { id: "720p", width: 1280, height: 800 }],
	},
	sources,
	system: { device: "Built-in Audio Analog Stereo (monitor)" },
	transcriber: { engine: "transcribe.cpp 0.6.0", model: "parakeet-tdt-0.6b-v2", backend: "cpu" },
	library_dir: "/home/kaito/Recordings/showtell",
	free_gb: 38,
	settings,
	shortcuts: Object.keys(KEYS).map((a) => shortcutEntry(a, `Ctrl+Alt+Shift+${KEYS[a]}`)).map((s) => ({ ...s, error: params.get("taken") === s.action ? `${s.text} is not available. The system or another app may be using it.` : null })),
};


/**
 * The speech models as the backend lists them: the catalog, then the user's own, with the same checks on adding. `?override=`
 * stands for SHOWTELL_MODEL.
 */
const CATALOG = [
	{ id: "parakeet-tdt-0.6b-v2", name: "Parakeet TDT 0.6B v2", scope: "english", languages: "English", license: "CC-BY-4.0", size_bytes: 729574912, default: true },
	{ id: "parakeet-tdt-0.6b-v3", name: "Parakeet TDT 0.6B v3", scope: "multilingual", languages: "25 European languages", license: "CC-BY-4.0", size_bytes: 739508576 },
	{ id: "parakeet-tdt_ctc-110m", name: "Parakeet TDT-CTC 110M", scope: "english", languages: "English", license: "CC-BY-4.0", size_bytes: 135373280 },
];
const modelStore = JSON.parse(sessionStorage.getItem("models") || "null") ?? { selected: null, custom: [], downloaded: ["parakeet-tdt-0.6b-v2"] };
const saveModels = () => params.has("keep") && sessionStorage.setItem("models", JSON.stringify(modelStore));
if (params.has("models")) {
	modelStore.custom = [{ id: "german-v1", label: "German dictation", scope: "multilingual", note: "German only", source: { kind: "url", url: "https://example.com/models/german-v1.gguf" } }];
}
function modelsJson() {
	const ids = [...CATALOG.map((m) => m.id), ...modelStore.custom.map((m) => m.id)];
	const selected = ids.includes(modelStore.selected) ? modelStore.selected : "parakeet-tdt-0.6b-v2";
	const override = params.get("override");
	const models = [
		...CATALOG.map((m) => ({ ...m, builtin: true, default: !!m.default, selected: m.id === selected, origin: `https://huggingface.co/handy-computer/${m.id}-gguf`, status: modelStore.downloaded.includes(m.id) ? "ready" : "download" })),
		...modelStore.custom.map((m) => ({
			id: m.id, name: m.label, scope: m.scope, builtin: false, default: false, selected: m.id === selected, languages: m.note || (m.scope === "english" ? "English" : "Several languages"),
			license: null, size_bytes: m.source.kind === "path" ? 1_234_567_890 : null, origin: m.source.path || m.source.url, status: m.source.kind === "path" ? "ready" : "download",
		})),
	];
	return { selected, transcribes_with: override ? override.split("/").pop().replace(/\.[^.]+$/, "") : selected, override, models };
}
function addModel({ label = "", source = "", scope, note, sha256, id }) {
	label = label.trim(); source = source.trim();
	if (!label) throw "give the model a label";
	if (label.length > 60) throw "the label is at most 60 characters, on one line";
	if (!source) throw "give the model's file or download URL";
	if (source.startsWith("http://")) throw `downloads must use https://, but ${source} does not`;
	if (sha256 && !/^[0-9a-f]{64}$/i.test(sha256.trim())) throw "a SHA-256 is 64 hexadecimal digits";
	let kind = "url";
	if (!source.startsWith("https://")) {
		if (!source.startsWith("/") && !source.startsWith("~/")) throw `${source} is not an absolute path. Start it with / or ~/, or give an https:// URL`;
		if (sha256) throw "a SHA-256 only applies to a download. showtell reads a file on this computer as it is";
		if (/missing|nothing/.test(source)) throw `${source} does not exist`;
		if (!/\.gguf$/.test(source)) throw `${source} is not a GGUF file, the format transcribe.cpp loads`;
		kind = "path";
	}
	if (!scope) throw "say whether the model is English only or multilingual";
	const taken = (x) => CATALOG.some((m) => m.id === x) || modelStore.custom.some((m) => m.id === x);
	const base = id || label.toLowerCase().replace(/[^a-z0-9._]+/g, "-").replace(/^-+|-+$/g, "");
	if (!base) throw "the label has no letters or digits to make an id of. Give one with --id";
	if (id && taken(id)) throw `a model with the id ${id} exists already`;
	let made = base;
	for (let n = 2; taken(made); n++) made = `${base}-${n}`;
	modelStore.custom.push({ id: made, label, scope, note: note?.trim() || null, source: kind === "path" ? { kind, path: source } : { kind, url: source } });
	saveModels();
	return modelsJson();
}

const phase = params.get("phase") || "idle";
const state = {
	phase,
	closing: params.has("closing"),
	mode: settings.mode,
	countdown: settings.countdown_s,
	countdown_s: settings.countdown_s,
	elapsed_ms: phase === "paused" ? 42000 : settings.mode === "meeting" ? 727000 : 42000,
	levels: { mic: 0.6, system: 0.75 },
	source_name: sourceName(),
	source_fallback: ["countdown", "recording", "drawing", "paused"].includes(phase) ? sourceFallback() : null,
	notice: params.get("notice"),
	no_call_audio: params.has("nocall"),
	no_mic_audio: params.has("nomic") ? params.get("nomic") || "Nothing has come from the mic for 10 s. Check that it is on and not muted." : null,
	system_audio: settings.system_audio,
	overlay_visible: settings.live,
	transcriber: params.get("transcriber") || "unloaded",
	processing: phase === "processing" ? {
		title: "Login button overlaps on narrow widths",
		duration_ms: 94000,
		steps: [
			{ name: "Video saved", status: "done", detail: "video.mp4 · 48 MB" },
			{ name: "Transcribing on-device", status: "running", detail: "" },
			{ name: "Key frames", status: "pending", detail: "up to 20" },
			{ name: "Bundle and README", status: "pending", detail: "" },
		],
		progress: 0.62,
		eta_s: 40,
	} : null,
	review_path: phase === "review" ? BUNDLE : null,
	error: phase === "error" ? { step: "screen capture", message: "ffmpeg x11grab exited with status 1: Cannot open display :0." } : null,
};

/** Every still the UI asked for: the area and the source's kind and id, when the request started and ended, whether it was refused, and the tag and image of the answer. */
export const stills = [];
/** What the screen looks like: it changes with every second grab of an area, and when the sources do. */
const grabbed = {};
let rearranged = 0;
const PREVIEW = params.get("preview");
/** The backend grabs this many stills at once and refuses any more on the spot. */
const MAX_GRABS = 2;
let grabs = 0;
async function previewSource({ area, maxEdge, known, source }) {
	const entry = { area: area.join(","), maxEdge, known, source, start: performance.now(), end: null, refused: grabs >= MAX_GRABS };
	stills.push(entry);
	if (entry.refused) {
		entry.end = entry.start;
		throw { kind: "paused", message: "Other stills are being grabbed." };
	}
	grabs++;
	await new Promise((r) => setTimeout(r, 120));
	grabs--;
	entry.end = performance.now();
	if (PREVIEW === "off") throw { kind: "unsupported", message: "Live preview is not available on this system yet." };
	if (params.get("failarea") === entry.area) throw { kind: "failed", message: "The area is outside the screen." };
	if (PREVIEW === "fail") throw { kind: "failed", message: "ffmpeg x11grab: Cannot open display :0." };
	// What macOS says without Screen Recording access: the text of `sck::SCREEN_PERMISSION`.
	if (PREVIEW === "denied") throw { kind: "failed", message: "Screen Recording permission is off for showtell. Turn it on in System Settings > Privacy & Security > Screen Recording, then restart showtell." };
	if (state.phase !== "idle") throw { kind: "paused", message: "The preview is off outside the setup screen." };
	const portrait = area[3] > area[2];
	grabbed[area] = (grabbed[area] ?? 0) + 1;
	const look = `${rearranged}.${params.has("frozen") ? 0 : Math.floor((grabbed[area] - 1) / 2)}`;
	entry.tag = `${area}@${maxEdge}#${look}`;
	entry.image = known === entry.tag ? null : new URL(`assets/clouds-${portrait ? "tall" : "desktop"}.png?look=${look}`, import.meta.url).href;
	return { tag: entry.tag, image: entry.image, width: portrait ? 320 : 427, height: portrait ? 400 : 267, taken_ms: Date.now() };
}

const listeners = {};
export function listen(event, cb) {
	(listeners[event] ||= []).push(cb);
	return Promise.resolve(() => {});
}
function emit(event, payload) {
	for (const cb of listeners[event] || []) cb(structuredClone(payload));
}
function setPhase(next, patch = {}) {
	Object.assign(state, { phase: next }, patch);
	emit("state", state);
}

const captionsVtt = "WEBVTT\n\n" + transcript.segments.map((s, i) => {
	const ts = (ms) => new Date(ms).toISOString().slice(11, 23);
	const who = transcript.speakers.find((p) => p.id === s.speaker).label;
	return `${i + 1}\n${ts(s.start_ms)} --> ${ts(s.end_ms)}\n<v ${who}>${s.text}\n`;
}).join("\n");
const captionsUrl = URL.createObjectURL(new Blob([captionsVtt], { type: "text/vtt" }));

export function fileUrl(path) {
	if (path.endsWith("video.mp4")) return new URL("../../fixtures/video/demo.mp4", import.meta.url).href;
	if (path.endsWith(".vtt")) return captionsUrl;
	if (path.endsWith(".png")) return new URL("assets/clouds-desktop.png", import.meta.url).href;
	return path;
}

const handlers = {
	get_state: () => state,
	get_setup: () => {
		const models = modelsJson();
		return { ...setup, mic: micJson(), models, transcriber: { ...setup.transcriber, model: models.transcribes_with }, source_fallback: sourceFallback() };
	},
	list_models: () => modelsJson(),
	set_model: ({ id }) => {
		if (!modelsJson().models.some((m) => m.id === id)) throw `no model with the id ${id}. \`showtell models list\` shows them`;
		modelStore.selected = id;
		saveModels();
		// The backend loads, and downloads when it must, in the background, and the panel waits for "loaded".
		state.transcriber = "loading";
		emit("state", state);
		setTimeout(() => {
			if (!modelStore.downloaded.includes(id)) modelStore.downloaded.push(id);
			state.transcriber = "loaded";
			emit("state", state);
		}, 400);
		return modelsJson();
	},
	add_model: ({ model }) => addModel(model),
	remove_model: ({ id }) => {
		if (CATALOG.some((m) => m.id === id)) throw `${id} comes with showtell and cannot be removed. Choose another model instead`;
		if (!modelStore.custom.some((m) => m.id === id)) throw `no model of yours has the id ${id}`;
		modelStore.custom = modelStore.custom.filter((m) => m.id !== id);
		saveModels();
		return modelsJson();
	},
	list_sources: () => sources,
	preview_source: previewSource,
	set_settings: ({ settings: s }) => {
		Object.assign(settings, parseSettings(s));
		if (params.has("keep")) sessionStorage.setItem("settings", JSON.stringify(settings));
		state.mode = settings.mode;
		state.countdown_s = settings.countdown_s;
		emit("state", state);
	},
	get_shortcuts: () => setup.shortcuts,
	// shortcuts.rs has the real rules. This refuses only a repeat, to show how the dialog reports one.
	set_shortcuts: ({ shortcuts }) => {
		const list = Object.keys(KEYS).map((a) => shortcutEntry(a, shortcuts[a]));
		const twice = list.find((s, i) => list.findIndex((o) => o.text === s.text) < i);
		if (twice) throw { action: twice.action, message: `${twice.text} is already used for ${list.find((s) => s.text === twice.text).label}.` };
		setup.shortcuts = list;
		emit("shortcuts", list);
	},
	hold_shortcuts: () => {},
	list_library: () => library,
	open_bundle: ({ path }) => setPhase("review", { review_path: path }),
	load_bundle: ({ path }) => ({ path, manifest, transcript, gaps: gaps(), kept: !params.has("gone") }),
	start_recording: () => setPhase(settings.countdown_s ? "countdown" : "recording", { countdown: settings.countdown_s, elapsed_ms: 0, source_name: sourceName(), source_fallback: sourceFallback() }),
	stop_recording: () => setPhase("processing"),
	toggle_pause: () => setPhase(state.phase === "paused" ? "recording" : "paused"),
	toggle_draw: () => setPhase(state.phase === "drawing" ? "recording" : "drawing"),
	toggle_overlay: () => { state.overlay_visible = !state.overlay_visible; emit("state", state); },
	cancel_countdown: () => setPhase("idle"),
	mark: ({ at }) => { console.log("mark", at); emit("toast", { text: "Marked", detail: "key frame queued" }); },
	go_idle: () => setPhase("idle", { review_path: null, error: null, source_fallback: null }),
	retry: () => setPhase("processing"),
	draw_commit: ({ ann }) => console.log("draw_commit", ann),
	draw_undo: () => console.log("draw_undo"),
	draw_clear: () => console.log("draw_clear"),
	copy_text: () => {},
	reveal: () => {},
	export_captions: ({ path }) => `${path}/captions.vtt`,
	set_title: ({ title }) => { manifest.title = title; },
	set_mark_label: ({ id, label }) => { const m = manifest.annotations.find((a) => a.id === id); if (m) m.label = label; },
	attach_transcript: ({ file }) => ({ offset_ms: 1800, matched_words: 2875, confidence: "high", file }),
	import_media: async ({ video, transcript }) => {
		await new Promise((done) => setTimeout(done, 300));
		for (const [name, path] of Object.entries({ video, transcript })) {
			if (typeof path !== "string") throw `invalid args \`${name}\` for command \`import_media\`: invalid type: ${JSON.stringify(path) ?? "missing"}, expected a string`;
			if (!path) throw `${name}: No such file or directory`;
		}
		const name = video.split("/").pop();
		if (name.startsWith("broken")) throw `${name} is not a video that can be read. Choose a video file, such as an .mp4, .mov, .mkv or .webm.`;
		return BUNDLE;
	},
};

/** Every command the UI sent, in order, so checks can assert what was saved and when discovery ran. */
export const calls = [];

export async function invoke(cmd, args) {
	calls.push({ cmd, args: structuredClone(args ?? null) });
	const h = handlers[cmd];
	if (!h) throw new Error(`mock: unknown command ${cmd}`);
	return structuredClone((await h(args)) ?? null);
}

if (params.has("live")) {
	setTimeout(() => emit("live", liveSample), 0);
}
export const liveSample = {
	lines: [
		{ t_ms: 1361000, speaker: "you", text: "Priya, can you share checkout on staging? I want the agent to see it.", draft: "" },
		{ t_ms: 1368000, speaker: "call", text: "Okay, sharing staging now, narrowed to tablet width.", draft: "" },
		{ t_ms: 1382000, speaker: "call", text: "So on anything under 768 pixels the login button slides under the search field.", draft: "" },
		{ t_ms: 1389000, speaker: "you", text: "Right, I see it. Let me mark that for the agent.", draft: "" },
		{ t_ms: 1395000, speaker: "call", text: "And the coupon field loses focus every time the total refreshes.", draft: "" },
		{ t_ms: 1401000, speaker: "you", text: "Okay, that's two. I'll box the coupon one as well.", draft: "" },
		{ t_ms: 1406000, speaker: "call", text: "Can the agent also check the mobile breakpoints", draft: "before we" },
	],
	marks: [{ t_ms: 1392000, label: "login overlap" }],
};
