import { updateLogo, invoke, listen, fmtTime, esc, isMock } from "./api.js";

const root = document.getElementById("root");
const caption = new URLSearchParams(location.search).get("layout") === "caption";
let live = { lines: [], marks: [] };
let pinned = true;

const chip = (speaker) => {
	const cls = speaker === "you" || speaker === "call" ? speaker : "a";
	const label = speaker === "you" ? "You" : speaker === "call" ? "Call" : speaker;
	return `<span class="spk ${cls}">${esc(label)}</span>`;
};

function timeline() {
	const items = [
		...live.lines.map((l) => ({ t: l.t_ms, line: l })),
		...live.marks.map((m) => ({ t: m.t_ms, mark: m })),
	];
	return items.sort((a, b) => a.t - b.t || (a.mark ? 1 : -1));
}

function renderSide() {
	const lines = document.getElementById("lines");
	const atBottom = lines.scrollHeight - lines.scrollTop - lines.clientHeight < 40;
	const items = timeline();
	lines.innerHTML = `<div class="stack">${items.length ? items.map(({ line, mark }) => mark
		? `<div class="mk"><span class="i i-flag"></span><span>Marked ${fmtTime(mark.t_ms)}${mark.label ? ` <span class="sep">·</span> ${esc(mark.label)}` : ""}</span></div>`
		: `<div class="ln ${line.draft ? `live ${line.speaker === "you" ? "you" : ""}` : ""}"><span class="tm">${fmtTime(line.t_ms)}</span><div><div class="who">${chip(line.speaker)}${line.draft ? `<span class="i i-wave" style="color:${line.speaker === "you" ? "var(--mint)" : "var(--violet)"}"></span>` : ""}</div><div class="tx">${esc(line.text)}${line.draft ? ` <span class="draft">${esc(line.draft)}</span><span class="caret"></span>` : ""}</div></div></div>`).join("")
		: `<div class="empty">Listening. Lines appear here as people talk.</div>`}</div>`;
	if (atBottom || pinned) lines.scrollTop = lines.scrollHeight;
}

function renderCaption() {
	const last = live.lines.slice(-2);
	root.innerHTML = `<div class="capbar">${last.length ? last.map((l, i) => `${chip(l.speaker)}<span class="ln2 ${i < last.length - 1 ? "old" : ""}">${esc(l.text)} <span class="draft">${esc(l.draft)}</span></span>`).join("") : `<span></span><span class="ln2 old">Listening…</span>`}</div>`;
	for (const line of root.querySelectorAll(".ln2")) line.scrollLeft = line.scrollWidth;
}

function shell() {
	root.innerHTML = `<div class="ov">
		<div class="titlebar">
			<img class="logo" src="assets/logo.svg" alt="">
			<span>live transcript</span><span class="sep">·</span><span style="color:#9DA2A9">on-device</span>
			<span class="grow"></span>
			<button class="tbtn ${pinned ? "on" : ""}" id="pin" title="Pin to the newest line"><span class="i i-pin"></span></button>
			<button class="tbtn" id="hide" title="Hide"><svg width="12" height="12" viewBox="0 0 12 12" shape-rendering="crispEdges" fill="currentColor"><rect x="2" y="8" width="8" height="2"/></svg></button>
		</div>
		<div class="ov-sub">
			<span class="i i-wave" style="color:var(--mint)"></span><span id="sources">listening</span><span class="grow"></span>
			<span class="chord" id="keys"></span>
		</div>
		<div class="ov-lines" id="lines"></div>
		<div class="ov-foot">
			<div class="legend"><span class="spk you">You</span><span>= mic</span><span class="gap"></span><span class="spk call">Call</span><span>= system audio</span></div>
			<div class="note">Dim text is provisional.<br>Final transcript after stop.</div>
		</div>
	</div>`;
	document.getElementById("pin").onclick = (e) => { pinned = !pinned; e.currentTarget.classList.toggle("on", pinned); if (pinned) renderSide(); };
	document.getElementById("hide").onclick = () => invoke("toggle_overlay").catch(console.error);
}

function render() {
	if (caption) renderCaption();
	else renderSide();
}

function onState(s) {
	updateLogo(s.phase);
	const el = document.getElementById("sources");
	const legend = document.querySelector(".legend");
	if (legend) legend.hidden = !s.system_audio;
	if (el) el.textContent = s.phase === "paused" ? "paused" : `listening · ${s.system_audio ? "2 sources" : "mic"}`;
}

function onShortcuts(list) {
	const { keys, text } = list.find((s) => s.action === "overlay");
	document.getElementById("keys").innerHTML = keys.map((k) => `<span class="kbd dark">${esc(k)}</span>`).join("");
	document.getElementById("hide").title = `Hide (${text})`;
}

if (caption) document.body.classList.add("caption");
else {
	shell();
	listen("shortcuts", onShortcuts);
	invoke("get_shortcuts").then(onShortcuts).catch(console.error);
}
render();
listen("live", (payload) => { live = { lines: payload.lines || [], marks: payload.marks || [] }; render(); });
listen("state", onState);
invoke("get_state").then(onState).catch(() => {});
if (isMock) {
	const { liveSample } = await import("./mock.js");
	live = liveSample;
	render();
}
