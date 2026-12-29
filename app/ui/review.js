import { invoke, fileUrl, mediaUrl, joinPath, fmtTime, esc } from "./api.js";
import { icon } from "./icons.js";

const NAMED_COLORS = ["var(--spk-a)", "var(--spk-b)", "var(--violet)", "var(--sky)", "var(--pink)"];
const KIND_ICON = { ink: "pen", box: "box", arrow: "arrow", spotlight: "spotlight", mark: "flag" };

/**
 * What the user pastes into an agent's chat: how to read this recording with the CLI. It names
 * the recording by its id, which the CLI finds from any folder, and holds no speech or labels from it.
 */
export function agentPrompt(path, { id, annotations = [] }) {
	const placed = annotations.find((a) => a.kind !== "mark" || a.at);
	const commands = [[`show ${id}`, "what was said, drawn and on screen, in time order"]];
	if (annotations.length) commands.push([`marks ${id}`, "each drawing and mark, with its words and picture"]);
	if (placed) commands.push([`frames ${id}@${placed.id} --crop`, `a close-up of ${placed.id}, if it is hard to read`]);
	return `Read the recording with these commands, starting with the first. To see the screen, open the pictures ${annotations.length ? "of what was drawn or marked, and others only if you need them" : "you need"}.

${commands.map(([command, prints]) => `showtell ${command}\n  ${prints}`).join("\n")}

If showtell or the recording is not found, read ${path}/README.md`;
}

/**
 * Why the player gave up. WebKitGTK plays through GStreamer: the H.264 decoder is in gstreamer1.0-libav, and
 * gstreamer1.0-plugins-bad has the WebVTT encoder it needs for a file with a subtitle track, as our recordings have.
 * Only the decoder can be asked about; a missing encoder looks the same as an unreadable file.
 */
function videoProblem(video) {
	const decodes = video.canPlayType('video/mp4; codecs="avc1.640028"') !== "";
	const cause = decodes ? "The video file could not be opened, or this computer is missing a media plugin." : "This computer has no H.264 decoder, so the video cannot play here. The key frames and transcript still work.";
	const install = document.documentElement.dataset.os === "linux" ? " On Ubuntu or Debian, run: sudo apt install gstreamer1.0-libav gstreamer1.0-plugins-bad, then restart showtell." : "";
	return { text: decodes ? "video unavailable" : "video needs an H.264 decoder", hint: cause + install };
}

function speakerStyles(speakers) {
	const out = {};
	let n = 0;
	for (const s of speakers) {
		if (s.id === "you" || s.source === "mic") out[s.id] = { cls: "you", color: "var(--spk-you)", label: s.label };
		else if (s.id === "call" || s.source === "system") out[s.id] = { cls: "call", color: "var(--spk-call)", label: s.label };
		else out[s.id] = { cls: "", color: NAMED_COLORS[n++ % NAMED_COLORS.length], label: s.label };
	}
	return out;
}

const annStart = (a) => a.kind === "mark" ? a.t : a.t_start;
const annKind = (a) => a.kind === "ink" ? a.style : a.kind;
const annIcon = (a) => a.style === "highlighter" ? "highlighter" : KIND_ICON[a.kind];

function annSummary(a) {
	if (a.kind === "mark") return a.at ? `at ${a.at[0]}, ${a.at[1]}` : "no position";
	const [x, y, w, h] = a.bbox;
	const geo = `${w} × ${h} at ${x}, ${y}`;
	if (a.kind === "arrow") return `${a.from.join(", ")} → ${a.to.join(", ")}`;
	if (a.kind === "spotlight") return `${a.shape} · ${geo}`;
	return geo;
}

/** Frames of a fast cadence share a second, so the tooltip gives the time to the hundredth. */
const frameTitle = (f) => `${esc(f.id)} · ${fmtTime(f.t)}.${String(Math.floor((f.t % 1000) / 10)).padStart(2, "0")} · ${esc(f.reason.replace("_", " "))}`;

function inlineTag(a) {
	if (a.kind === "mark") return `<span class="tag rec"><span class="i i-flag"></span>mark ${esc(a.id)}${a.label ? ` · ${esc(a.label)}` : ""}</span>`;
	return `<span class="tag"><span class="i i-${annIcon(a)}"></span>${esc(annKind(a))} ${esc(a.id)}</span>`;
}

function highlight(text, q) {
	const safe = esc(text);
	if (!q) return safe;
	const i = text.toLowerCase().indexOf(q);
	if (i < 0) return safe;
	return `${esc(text.slice(0, i))}<mark>${esc(text.slice(i, i + q.length))}</mark>${esc(text.slice(i + q.length))}`;
}

function fmtDate(iso) {
	const d = new Date(iso);
	if (isNaN(d)) return iso;
	return d.toLocaleString("en-AU", { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit", hour12: false });
}

export async function renderReview(main, path, ctx) {
	main.innerHTML = `<div class="centred"><div class="sub">Opening ${esc(path)}…</div></div>`;
	let bundle;
	try {
		bundle = await invoke("load_bundle", { path });
	} catch (err) {
		main.innerHTML = `<div class="centred"><div class="retro err"><div class="titlebar"><span>showtell · open bundle</span></div><div class="body"><div><div class="bt">Could not open this bundle</div><div>${esc(String(err))}</div></div></div><div class="actions"><button class="rbtn def" data-act="idle">Back</button></div></div></div>`;
		return;
	}
	const { manifest: m, transcript: tr } = bundle;
	const dur = Math.max(1, m.duration_ms);
	const speakers = tr?.speakers || [];
	const spk = speakerStyles(speakers);
	const segments = tr?.segments || [];
	const anns = (m.annotations || []).slice().sort((a, b) => annStart(a) - annStart(b));
	const frames = (m.frames || []).slice().sort((a, b) => a.t - b.t);
	const bySegment = new Map();
	for (const a of anns) {
		const t = annStart(a);
		const segment = segments.findLast((g) => g.start_ms <= t && t < g.end_ms);
		if (segment) {
			if (!bySegment.has(segment)) bySegment.set(segment, []);
			bySegment.get(segment).push(a);
		}
	}
	const marks = anns.filter((a) => a.kind === "mark");
	const imp = (m.imports || [])[0];
	const view = { tab: "transcript", q: "", videoOk: true, now: 0 };

	const speakerTag = (id) => {
		const s = spk[id] || { cls: "", color: "var(--graphite)", label: id };
		return `<span class="spk ${s.cls}" style="color:${s.color}">${esc(s.label)}</span>`;
	};

	const metaTags = [
		`<span class="tag ink"><span class="i i-${m.mode === "meeting" ? "captions" : m.mode === "import" ? "import" : "pen"}"></span>${esc(m.mode)}</span>`,
		`<span class="tag">${esc(fmtDate(m.created_at))}</span>`,
		`<span class="tag">${fmtTime(m.duration_ms)}</span>`,
		`<span class="tag">${m.video.width}×${m.video.height} · ${m.video.fps} fps</span>`,
		m.source ? `<span class="tag src-tag" title="${esc(m.source.name)}"><span class="i i-${m.source.kind === "window" ? "window" : "display"}"></span><span class="src-name">${esc(m.source.name)}</span></span>` : "",
		`<span class="tag">${speakers.length} speaker${speakers.length === 1 ? "" : "s"}</span>`,
		`<span class="tag ${marks.length ? "rec" : ""}">${marks.length} mark${marks.length === 1 ? "" : "s"}</span>`,
		`<span class="tag">${anns.length - marks.length} drawing${anns.length - marks.length === 1 ? "" : "s"}</span>`,
		`<span class="tag">${frames.length} frame${frames.length === 1 ? "" : "s"}</span>`,
		imp ? `<span class="tag mint"><span class="i i-import"></span>${esc(imp.file.split("/").pop())} · ${imp.offset_ms >= 0 ? "+" : ""}${(imp.offset_ms / 1000).toFixed(1)} s · ${esc(imp.confidence)}</span>` : "",
	].join("");

	const lanes = speakers.filter((s) => segments.some((g) => g.speaker === s.id)).map((s) => `
		<div class="lane"><span class="ln" style="color:${spk[s.id].color}">${esc(s.label)}</span><div class="tr">${segments.filter((g) => g.speaker === s.id).map((g) =>
			`<i style="left:${(g.start_ms / dur) * 100}%;width:${((g.end_ms - g.start_ms) / dur) * 100}%;background:${spk[s.id].color}" title="${esc(g.text)}"></i>`).join("")}</div></div>`).join("");
	const annLane = `<div class="lane"><span class="ln">Drawn</span><div class="tr">${anns.map((a) => a.kind === "mark"
		? `<i class="mk" style="left:${(a.t / dur) * 100}%" title="mark ${esc(a.label || "")}"></i>`
		: `<i class="ann" style="left:${(a.t_start / dur) * 100}%;width:${((a.t_end - a.t_start) / dur) * 100}%;background:${esc(a.color || "#FF514D")}" title="${a.kind}"></i>`).join("")}</div></div>`;
	const frameLane = `<div class="lane"><span class="ln">Frames</span><div class="tr">${frames.map((f) => `<i class="fr" style="left:${(f.t / dur) * 100}%" title="${frameTitle(f)}"></i>`).join("")}</div></div>`;
	const ticks = [0, 0.25, 0.5, 0.75, 1].map((f) => `<span>${fmtTime(f * dur)}</span>`).join("");

	const captions = m.captions ? mediaUrl(joinPath(path, m.captions)) : "";
	// What the recording lacks and why. Its saved capture can be transcribed again.
	const again = m.transcript?.error && bundle.kept ? `<button class="btn ghost sm" data-rv="transcribe">Transcribe again</button>` : "";
	const gaps = (bundle.gaps || []).length ? `<div class="src-warn rv-gaps" role="status">${icon("warn")}<div>${bundle.gaps.map((g) => `<p>${esc(g)}</p>`).join("")}</div>${again}</div>` : "";
	main.innerHTML = `<div class="review ${gaps ? "has-gaps" : ""}">
		<div class="rv-head">
			<div class="tl">
				<span class="label mint">Review · ready for your agent</span>
				<input class="rv-title heading" id="rv-title" value="${esc(m.title)}" spellcheck="false" title="Click to rename">
				<div class="meta">${metaTags}</div>
				${gaps}
			</div>
			<button class="btn primary" data-act="idle"><span class="i i-rec" style="color:var(--rec)"></span>New recording</button>
		</div>
		<div class="rv-left">
			<div class="player" id="player">
				<video id="video" controls preload="metadata" crossorigin="anonymous" src="${esc(mediaUrl(joinPath(path, m.video.file)))}">${captions ? `<track kind="captions" label="Transcript" srclang="${esc(tr?.language || "en")}" src="${esc(captions)}" default>` : ""}</video>
			</div>
			<div class="card timeline">
				<div class="tracks" id="tracks">${lanes}${annLane}${frameLane}<div class="playhead" id="playhead" style="left:74px"></div></div>
				<div class="axis"><span></span><div class="ticks">${ticks}</div></div>
			</div>
			<div class="actions-row">
				<button class="btn ghost sm" data-rv="copy-path"><span class="i i-copy"></span>Copy path</button>
				<button class="btn ghost sm" data-rv="reveal"><span class="i i-folder"></span>Reveal in folder</button>
				<button class="btn ghost sm" data-rv="export"><span class="i i-captions"></span>Export captions .vtt</button>
				<button class="btn ghost sm" data-rv="attach"><span class="i i-import"></span>Attach transcript…</button>
			</div>
		</div>
		<div class="rv-right">
			<div class="card tabs">
				<div class="bar-top">
					<button class="tab" data-tab="transcript">Transcript<span class="n">${segments.length}</span></button>
					<button class="tab" data-tab="annotations">Annotations<span class="n">${anns.length}</span></button>
					<button class="tab" data-tab="frames">Frames<span class="n">${frames.length}</span></button>
					<label class="field search"><span class="i i-eye faint"></span><input id="rv-search" placeholder="Search" spellcheck="false"></label>
				</div>
				<div class="list" id="rv-list"></div>
			</div>
			<div class="terminal agent">
				<div class="head"><span class="i i-agent" style="color:var(--mint)"></span>Give this to your agent<span class="grow"></span><span class="label" style="color:#7E848C" title="The prompt names the recording. It holds none of its speech, labels or pictures.">paths only</span></div>
				<div class="inner"><pre id="rv-preview">${esc(agentPrompt(path, m))}</pre></div>
				<div class="foot"><span>Paste it into your agent's chat</span><button class="btn white sm" id="rv-copy"><span class="i i-copy"></span>Copy for agent</button></div>
			</div>
		</div>
	</div>`;

	const $ = (id) => main.querySelector(`#${id}`);
	const video = $("video");
	const player = $("player");
	const playhead = $("playhead");
	const list = $("rv-list");

	function nearestFrame(ms) {
		return frames.reduce((best, f) => (!best || Math.abs(f.t - ms) < Math.abs(best.t - ms) ? f : best), null);
	}

	function showFallback() {
		view.videoOk = false;
		const f = nearestFrame(view.now);
		const why = videoProblem(video);
		const tag = (text) => `<span class="tag fallback" title="${esc(why.hint)}">${text}</span>`;
		player.innerHTML = f
			? `<img id="still" src="${esc(fileUrl(joinPath(path, f.file)))}" alt="">${tag(`key frame ${esc(f.id)} · ${fmtTime(f.t)} · ${why.text}`)}`
			: tag(`${why.text}, no key frames`);
	}

	function setNow(ms) {
		view.now = Math.max(0, Math.min(dur, ms));
		const tracks = $("tracks");
		const w = tracks.clientWidth - 74;
		playhead.style.left = `${74 + (view.now / dur) * w}px`;
		for (const row of list.querySelectorAll(".row-t")) row.classList.toggle("now", view.now >= +row.dataset.s && view.now < +row.dataset.e);
	}

	function seek(ms) {
		setNow(ms);
		if (view.videoOk) { video.currentTime = ms / 1000; }
		else showFallback();
	}

	video.addEventListener("error", showFallback);
	video.querySelector("source")?.addEventListener("error", showFallback);
	video.addEventListener("timeupdate", () => setNow(video.currentTime * 1000));
	video.addEventListener("loadedmetadata", () => { if (video.textTracks[0]) video.textTracks[0].mode = "showing"; });

	$("tracks").addEventListener("click", (e) => {
		const r = $("tracks").getBoundingClientRect();
		const x = e.clientX - r.left - 74;
		if (x >= 0) seek((x / (r.width - 74)) * dur);
	});

	function renderList() {
		for (const b of main.querySelectorAll("[data-tab]")) b.classList.toggle("on", b.dataset.tab === view.tab);
		const q = view.q.toLowerCase();
		let html = "";
		if (view.tab === "transcript") {
			html = segments.filter((g) => !q || g.text.toLowerCase().includes(q) || (spk[g.speaker]?.label || "").toLowerCase().includes(q)).map((g) => {
				const tags = (bySegment.get(g) || []).map(inlineTag).join("");
				return `<div class="row-t" data-seek="${g.start_ms}" data-s="${g.start_ms}" data-e="${g.end_ms}"><span class="tm">${fmtTime(g.start_ms)}</span><div><div class="who">${speakerTag(g.speaker)}</div><div class="tx">${highlight(g.text, q)}</div>${tags ? `<div class="refs">${tags}</div>` : ""}</div></div>`;
			}).join("") || `<div class="none">${segments.length ? "No lines match." : m.transcript?.error ? "Transcription failed, so this recording has no words yet." : "No transcript in this bundle. Attach one below the player."}</div>`;
		} else if (view.tab === "annotations") {
			html = anns.filter((a) => !q || `${a.kind} ${a.style || ""} ${a.label || ""} ${a.id}`.toLowerCase().includes(q)).map((a) => `
				<div class="ann-row" data-seek="${annStart(a)}"><span class="tm">${fmtTime(annStart(a))}</span>
					<span class="i i-${annIcon(a)}" style="color:${a.kind === "mark" ? "var(--rec)" : esc(a.color || "var(--ink)")}"></span>
					${a.kind === "mark"
						? `<input data-label="${esc(a.id)}" value="${esc(a.label || "")}" placeholder="${a.at ? `Mark at ${a.at.join(", ")}` : "Label this mark"}" spellcheck="false">`
						: `<span><b style="font-weight:600">${esc(annKind(a))}</b> <span class="geo">${esc(annSummary(a))}</span></span>`}
					<span class="geo">${esc(a.id)}${a.kind !== "mark" && a.t_cleared != null ? ` · cleared ${fmtTime(a.t_cleared)}` : ""}</span></div>`).join("") || `<div class="none">Nothing drawn or marked.</div>`;
		} else {
			const fs = frames.filter((f) => !q || `${f.id} ${f.reason}`.toLowerCase().includes(q));
			html = fs.length ? `<div class="frames-grid">${fs.map((f) => `<button class="frame-card" data-seek="${f.t}" title="${frameTitle(f)}"><img src="${esc(fileUrl(joinPath(path, f.file)))}" alt="" loading="lazy"><div class="fm"><span>${esc(f.id)} ${fmtTime(f.t)}</span><span class="why">${f.reason === "scene_change" ? "scene" : esc(f.reason)}</span></div></button>`).join("")}</div>` : `<div class="none">No key frames.</div>`;
		}
		list.innerHTML = html;
		setNow(view.now);
	}

	list.addEventListener("click", (e) => {
		if (e.target.closest("input")) return;
		const row = e.target.closest("[data-seek]");
		if (row) {
			if (row.classList.contains("frame-card")) video.pause();
			seek(+row.dataset.seek);
		}
	});
	list.addEventListener("change", (e) => {
		const id = e.target.dataset.label;
		if (!id) return;
		const a = anns.find((x) => x.id === id);
		a.label = e.target.value.trim();
		ctx.call("set_mark_label", { path, id, label: a.label }).then(() => ctx.toast({ text: "Mark labelled", detail: a.label }));
	});
	$("rv-search").addEventListener("input", (e) => { view.q = e.target.value.trim(); renderList(); });
	main.querySelector(".bar-top").addEventListener("click", (e) => {
		const t = e.target.closest("[data-tab]");
		if (t) { view.tab = t.dataset.tab; renderList(); }
	});

	const title = $("rv-title");
	title.addEventListener("keydown", (e) => { if (e.key === "Enter") title.blur(); if (e.key === "Escape") { title.value = m.title; title.blur(); } });
	title.addEventListener("change", async () => {
		const next = title.value.trim();
		if (!next || next === m.title) { title.value = m.title; return; }
		await ctx.call("set_title", { path, title: next });
		m.title = next;
		ctx.refreshLibrary();
	});

	$("rv-copy").addEventListener("click", async () => {
		await ctx.call("copy_text", { text: $("rv-preview").textContent });
		ctx.toast({ text: "Copied the prompt", detail: "paste it into your agent's chat" });
	});

	main.querySelector('[data-rv="transcribe"]')?.addEventListener("click", () => ctx.call("retry", { path }));

	main.querySelector(".actions-row").addEventListener("click", async (e) => {
		const act = e.target.closest("[data-rv]")?.dataset.rv;
		if (act === "copy-path") { await ctx.call("copy_text", { text: path }); ctx.toast({ text: "Copied path", detail: path.split("/").pop() }); }
		else if (act === "reveal") ctx.call("reveal", { path });
		else if (act === "export") { const out = await ctx.call("export_captions", { path }); ctx.toast({ text: "Exported captions", detail: out }); }
		else if (act === "attach") ctx.openDialog({
			title: "showtell · attach transcript",
			body: `Attach a meeting transcript (Zoom or Teams .vtt, .srt, .txt). showtell aligns it to the on-device words and takes speaker names from it.
				<label class="rlabel">Transcript file<input class="rfield" name="file" value="fixtures/transcripts/call-2spk.zoom.vtt" spellcheck="false"></label>`,
			actions: [{ act: "cancel", label: "Cancel" }, { act: "attach", label: "Attach", def: true }],
			onAction: async (_, v) => {
				const r = await ctx.call("attach_transcript", { path, file: v.file });
				ctx.toast({ text: "Transcript attached", detail: `${r.offset_ms >= 0 ? "+" : ""}${(r.offset_ms / 1000).toFixed(1)} s · ${r.matched_words} words · ${r.confidence}` });
				renderReview(main, path, ctx);
			},
		});
	});

	renderList();
}
