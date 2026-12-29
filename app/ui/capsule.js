import { updateLogo, invoke, listen, fmtTime, esc, meter } from "./api.js";

const cap = document.getElementById("cap");
const controls = document.getElementById("controls");
let state = null;
let setup = null;
let clock = { base: 0, at: 0, running: false };

const btn = (act, icon, cls = "", title = "") => `<button class="cbtn ${cls}" data-act="${act}" title="${title}"><span class="i i-${icon}"></span></button>`;

function elapsed() {
	return clock.base + (clock.running ? performance.now() - clock.at : 0);
}

function sources() {
	const name = state.source_name || setup?.display?.name || "Screen";
	const parts = [name, "mic"];
	if (state.system_audio) parts.push("call audio");
	return esc(parts.join(" + "));
}

/** The meters. A mic that is not heard shows that in place of its meter, which is flat then anyway. */
function levels() {
	const { mic = 0, system = 0 } = state.levels || {};
	// A meeting has a second meter and may have "No call audio" too, so there it says less.
	const nomic = state.no_mic_audio ? `<span class="nocall nomic" title="${esc(state.no_mic_audio)}"><span class="i i-mic"></span>${state.system_audio ? "No mic" : "No mic audio"}</span>` : "";
	if (!state.system_audio) return nomic || `<span class="lvl"><span class="i i-mic"></span><span class="meter">${meter(mic, 8)}</span></span>`;
	return (nomic || `<span class="lvl"><span class="spk you">YOU</span><span class="meter">${meter(mic, 6)}</span></span>`)
		+ `<span class="lvl"><span class="spk call">CALL</span><span class="meter">${meter(system, 6)}</span></span>`;
}

function render() {
	if (!state) return;
	const meeting = state.mode === "meeting";
	const time = `<span class="time" id="time">${fmtTime(elapsed())}</span>`;
	const nocall = state.system_audio && state.no_call_audio ? `<span class="nocall"><span class="i i-speaker"></span>No call audio</span>` : "";
	const said = state.notice || state.source_fallback;
	const alert = said && state.phase !== "idle" && state.phase !== "processing" ? `<span class="alert" role="status" title="${esc(said)}">${esc(said)}</span>` : "";
	cap.className = "capsule dark";
	switch (state.phase) {
		case "countdown": {
			const n = Math.max(1, state.countdown || 3);
			const ticks = [3, 2, 1].map((t) => `<i class="${t >= n ? "on" : ""}"></i>`).join("");
			controls.innerHTML = `<span class="count">${n}</span><span class="ticks">${ticks}</span><span class="vr"></span>`
				+ `<span class="msg">${sources()} in ${n} s <em>·</em> <span class="kbd dark">Esc</span> cancels</span><span class="grow"></span>`
				+ `<span class="btns">${btn("cancel_countdown", "close", "", "Cancel (Esc)")}</span>`;
			break;
		}
		case "paused":
			cap.className = "capsule dark paused";
			controls.innerHTML = `<span class="i i-pause" style="color:var(--ink-amber)"></span>${time}<span class="mode">PAUSED</span><span class="vr"></span>`
				+ `<span class="msg"><em>screen and audio paused</em></span>${nocall}<span class="grow"></span><span class="vr"></span>`
				+ `<span class="btns">${btn("toggle_pause", "play", "resume", "Resume")}${btn("stop_recording", "stop", "stop", "Stop and save")}</span>`;
			break;
		case "recording":
		case "drawing": {
			const drawing = state.phase === "drawing";
			const mode = drawing ? "DRAWING" : meeting ? "MEETING" : "WALKTHROUGH";
			controls.innerHTML = `<span class="i i-rec recdot"></span>${time}<span class="mode">${mode}</span><span class="vr"></span>${levels()}${nocall}<span class="grow"></span><span class="vr"></span>`
				+ `<span class="btns">${btn("toggle_draw", "pen", drawing ? "on" : "", "Draw")}${btn("mark", "flag", "", "Mark this moment")}`
				+ btn("toggle_overlay", "captions", state.overlay_visible ? "on" : "", "Transcript overlay")
				+ `${btn("toggle_pause", "pause", "", "Pause")}${btn("stop_recording", "stop", "stop", "Stop and save")}</span>`;
			break;
		}
		default:
			controls.innerHTML = `<span class="i i-rec" style="color:#6B7078"></span><span class="msg"><em>${state.phase === "processing" ? "processing the last recording" : "not recording"}</em></span>`;
	}
	controls.insertAdjacentHTML("beforeend", alert);
	cap.classList.toggle("has-alert", !!alert);
	for (const el of cap.querySelectorAll("*")) if (!el.closest("button")) el.setAttribute("data-tauri-drag-region", "");
}

function apply(next) {
	const previous = state;
	updateLogo(next.phase);
	state = next;
	const running = state.phase === "recording" || state.phase === "drawing";
	clock = { base: state.elapsed_ms || 0, at: performance.now(), running };
	const same = previous?.phase === state.phase && previous.overlay_visible === state.overlay_visible && previous.no_call_audio === state.no_call_audio
		&& previous.no_mic_audio === state.no_mic_audio && previous.notice === state.notice && previous.source_fallback === state.source_fallback;
	if (running && same) {
		const meters = cap.querySelectorAll(".meter");
		const [mic, system] = state.no_mic_audio ? [null, meters[0]] : [meters[0], meters[1]];
		if (mic) mic.innerHTML = meter(state.levels.mic, state.system_audio ? 6 : 8);
		if (system) system.innerHTML = meter(state.levels.system, 6);
	} else render();
}

cap.addEventListener("click", (e) => {
	const b = e.target.closest("button[data-act]");
	if (!b) return;
	const act = b.dataset.act;
	invoke(act, act === "mark" ? { at: null } : {}).catch(console.error);
});

document.addEventListener("keydown", (e) => {
	if (e.key === "Escape" && state?.phase === "countdown") invoke("cancel_countdown").catch(console.error);
});

setInterval(() => {
	if (!clock.running) return;
	const el = document.getElementById("time");
	if (el) el.textContent = fmtTime(elapsed());
}, 250);

listen("state", apply);
setup = await invoke("get_setup").catch(() => null);
apply(await invoke("get_state"));
