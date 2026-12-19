import { invoke, isMock, mediaUrl } from "./api.js";

const COLORS = ["#FF514D", "#FFC53D", "#22B8F0"];
const INK_WIDTH = { pen: 4, highlighter: 12 };
const TOOL_KEYS = { p: "pen", h: "highlighter", b: "box", a: "arrow", s: "spotlight" };
const MIN_DRAG = 4;

const canvas = document.getElementById("ink");
const ctx = canvas.getContext("2d");
const sizeTag = document.getElementById("size");
const shotImg = document.getElementById("shot");

const ui = { tool: "box", color: COLORS[0], spotShape: "rect" };
let shapes = [];
const ops = [];
let drag = null;
let pointer = [0, 0];

// The canvas is in video pixels (`w`×`h`), whatever the window's size in screen
// pixels or points. A frozen `shot` is only the backdrop; without one the
// surface is a transparent window over the live screen.
const params = new URLSearchParams(location.search);
const shot = params.get("shot");
canvas.width = Number(params.get("w")) || window.innerWidth;
canvas.height = Number(params.get("h")) || window.innerHeight;
if (shot) whenShown(showStill);
else if (params.has("w")) document.documentElement.classList.add("live");
else document.body.classList.add("dotgrid");

/** On X11 this page waits in a hidden window, and the still is taken just before the window shows. */
function whenShown(run) {
	if (!document.hidden) run();
	else document.addEventListener("visibilitychange", run, { once: true });
}

/** The window can be seen once the still is painted in it, or at once when there is no still to paint. */
async function showStill() {
	shotImg.src = mediaUrl(shot);
	await shotImg.decode().catch(() => {});
	requestAnimationFrame(() => requestAnimationFrame(() => invoke("draw_ready").catch(console.error)));
}

function position(e) {
	const x = Math.round(e.clientX * canvas.width / canvas.clientWidth);
	const y = Math.round(e.clientY * canvas.height / canvas.clientHeight);
	return [Math.min(canvas.width - 1, Math.max(0, x)), Math.min(canvas.height - 1, Math.max(0, y))];
}

function bboxOf(xs, ys) {
	const x0 = Math.round(Math.min(...xs)), y0 = Math.round(Math.min(...ys));
	const x1 = Math.round(Math.max(...xs)), y1 = Math.round(Math.max(...ys));
	return [x0, y0, x1 - x0, y1 - y0];
}

function annFromDrag(d, x, y, now) {
	const base = { color: d.color, duration_ms: Math.round(now - d.t0) };
	const [x0, y0] = d.start;
	switch (d.tool) {
		case "pen":
		case "highlighter":
			return { ...base, kind: "ink", style: d.tool, width: INK_WIDTH[d.tool], points: d.points, bbox: bboxOf(d.points.map((p) => p[0] + x0), d.points.map((p) => p[1] + y0)) };
		case "box":
			return { ...base, kind: "box", bbox: bboxOf([x0, x], [y0, y]) };
		case "arrow":
			return { ...base, kind: "arrow", from: [x0, y0], to: [Math.round(x), Math.round(y)], bbox: bboxOf([x0, x], [y0, y]) };
		case "spotlight":
			return { ...base, kind: "spotlight", shape: d.spotShape, bbox: bboxOf([x0, x], [y0, y]) };
	}
}

function absPoints(ann) {
	const [x0, y0] = ann.origin;
	return ann.points.map(([dx, dy]) => [x0 + dx, y0 + dy]);
}

function strokeInk(ann) {
	const pts = absPoints(ann);
	ctx.save();
	ctx.strokeStyle = ann.color;
	ctx.lineWidth = ann.width;
	ctx.lineCap = "round";
	ctx.lineJoin = "round";
	if (ann.style === "highlighter") ctx.globalAlpha = 0.42;
	ctx.beginPath();
	pts.forEach(([x, y], i) => (i ? ctx.lineTo(x, y) : ctx.moveTo(x, y)));
	if (pts.length === 1) ctx.lineTo(pts[0][0] + 0.1, pts[0][1]);
	ctx.stroke();
	ctx.restore();
}

function strokeBox(ann) {
	const [x, y, w, h] = ann.bbox;
	ctx.save();
	ctx.strokeStyle = ann.color;
	ctx.lineWidth = 4;
	ctx.beginPath();
	if (ctx.roundRect) ctx.roundRect(x, y, w, h, 3);
	else ctx.rect(x, y, w, h);
	ctx.stroke();
	ctx.restore();
}

function strokeArrow(ann) {
	const [fx, fy] = ann.from, [tx, ty] = ann.to;
	const ang = Math.atan2(ty - fy, tx - fx);
	const head = 18;
	ctx.save();
	ctx.strokeStyle = ctx.fillStyle = ann.color;
	ctx.lineWidth = 4;
	ctx.lineCap = "round";
	ctx.beginPath();
	ctx.moveTo(fx, fy);
	ctx.lineTo(tx - Math.cos(ang) * head * 0.6, ty - Math.sin(ang) * head * 0.6);
	ctx.stroke();
	ctx.beginPath();
	ctx.moveTo(tx, ty);
	ctx.lineTo(tx - head * Math.cos(ang - 0.45), ty - head * Math.sin(ang - 0.45));
	ctx.lineTo(tx - head * Math.cos(ang + 0.45), ty - head * Math.sin(ang + 0.45));
	ctx.closePath();
	ctx.fill();
	ctx.restore();
}

function spotPath(ann) {
	const [x, y, w, h] = ann.bbox;
	ctx.beginPath();
	if (ann.shape === "ellipse") ctx.ellipse(x + w / 2, y + h / 2, w / 2, h / 2, 0, 0, Math.PI * 2);
	else ctx.rect(x, y, w, h);
}

function render(preview) {
	const all = preview ? [...shapes, preview] : shapes;
	ctx.clearRect(0, 0, canvas.width, canvas.height);
	const spots = all.filter((a) => a.kind === "spotlight");
	if (spots.length) {
		ctx.save();
		ctx.fillStyle = "rgba(0, 0, 0, .45)";
		ctx.fillRect(0, 0, canvas.width, canvas.height);
		ctx.globalCompositeOperation = "destination-out";
		for (const s of spots) { spotPath(s); ctx.fill(); }
		ctx.restore();
		for (const s of spots) {
			ctx.save();
			ctx.strokeStyle = s.color;
			ctx.lineWidth = 2;
			spotPath(s);
			ctx.stroke();
			ctx.restore();
		}
	}
	for (const a of all) {
		if (a.kind === "ink") strokeInk(a);
		else if (a.kind === "box") strokeBox(a);
		else if (a.kind === "arrow") strokeArrow(a);
	}
}

function showSize(bbox) {
	const [x, y, w, h] = bbox;
	sizeTag.textContent = `${w} × ${h}`;
	sizeTag.style.display = "block";
	sizeTag.style.left = `${(x + w) * canvas.clientWidth / canvas.width + 6}px`;
	sizeTag.style.top = `${(y + h) * canvas.clientHeight / canvas.height + 6}px`;
}

canvas.addEventListener("pointerdown", (e) => {
	if (e.button !== 0) return;
	canvas.setPointerCapture?.(e.pointerId);
	const start = position(e);
	drag = { tool: ui.tool, color: ui.color, spotShape: ui.spotShape, start, t0: performance.now(), points: [[0, 0, 0]] };
});

canvas.addEventListener("pointermove", (e) => {
	pointer = position(e);
	if (!drag) return;
	const now = performance.now();
	const [x, y] = pointer;
	if (drag.tool === "pen" || drag.tool === "highlighter") {
		drag.points.push([x - drag.start[0], y - drag.start[1], Math.round(now - drag.t0)]);
	}
	const ann = annFromDrag(drag, x, y, now);
	render(withOrigin(ann, drag));
	if (drag.tool === "box" || drag.tool === "spotlight") showSize(ann.bbox);
});

function withOrigin(ann, d) {
	return ann.kind === "ink" ? { ...ann, origin: d.start } : ann;
}

function finish(e) {
	if (!drag) return;
	const d = drag;
	drag = null;
	sizeTag.style.display = "none";
	const [x, y] = position(e);
	const ann = annFromDrag(d, x, y, performance.now());
	const [, , w, h] = ann.bbox;
	if (Math.max(w, h) < MIN_DRAG) { render(); return; }
	shapes.push(withOrigin(ann, d));
	ops.push({ op: "add" });
	render();
	const record = ann.points ? { ...ann, points: ann.points.map(([dx, dy, t]) => [Math.round(d.start[0] + dx), Math.round(d.start[1] + dy), t]) } : ann;
	invoke("draw_commit", { ann: record }).catch(console.error);
}
canvas.addEventListener("pointerup", finish);
canvas.addEventListener("pointercancel", () => { drag = null; sizeTag.style.display = "none"; render(); });

function undo() {
	const last = ops.pop();
	if (!last) return;
	if (last.op === "add") shapes.pop();
	else shapes = last.prev;
	render();
	invoke("draw_undo").catch(console.error);
}

function clearAll() {
	if (!shapes.length) return;
	ops.push({ op: "clear", prev: shapes });
	shapes = [];
	render();
	invoke("draw_clear").catch(console.error);
}

function markHere() {
	const at = [...pointer];
	invoke("mark", { at }).catch(console.error);
	const pin = document.createElement("div");
	pin.className = "pin";
	pin.innerHTML = `<span class="i i-flag"></span>mark`;
	pin.style.left = `${at[0] * canvas.clientWidth / canvas.width}px`;
	pin.style.top = `${at[1] * canvas.clientHeight / canvas.height}px`;
	document.body.appendChild(pin);
	setTimeout(() => pin.remove(), 1600);
}

function done() {
	invoke("toggle_draw").catch(console.error);
}

function setTool(tool) {
	if (tool === "spotlight" && ui.tool === "spotlight") ui.spotShape = ui.spotShape === "rect" ? "ellipse" : "rect";
	ui.tool = tool;
	syncToolbar();
}

function syncToolbar() {
	for (const b of document.querySelectorAll("[data-tool]")) b.classList.toggle("on", b.dataset.tool === ui.tool);
	for (const b of document.querySelectorAll("[data-color]")) b.classList.toggle("on", b.dataset.color === ui.color);
	document.getElementById("spot-shape").className = `shape ${ui.spotShape}`;
}

document.getElementById("toolbar").addEventListener("click", (e) => {
	const b = e.target.closest("button");
	if (!b) return;
	if (b.dataset.tool) setTool(b.dataset.tool);
	else if (b.dataset.color) { ui.color = b.dataset.color; syncToolbar(); }
	else if (b.dataset.act === "undo") undo();
	else if (b.dataset.act === "clear") clearAll();
	else if (b.dataset.act === "done") done();
	document.body.focus();
});

document.addEventListener("keydown", (e) => {
	const k = e.key.toLowerCase();
	if ((e.ctrlKey || e.metaKey) && k === "z") { e.preventDefault(); undo(); return; }
	if (e.ctrlKey || e.metaKey || e.altKey) return;
	if (k === "escape") done();
	else if (TOOL_KEYS[k]) setTool(TOOL_KEYS[k]);
	else if (k >= "1" && k <= "3") { ui.color = COLORS[Number(k) - 1]; syncToolbar(); }
	else if (k === "c") clearAll();
	else if (k === "m") markHere();
	else return;
	e.preventDefault();
});

syncToolbar();
render();
window.addEventListener("load", () => { window.focus(); document.body.focus(); });
document.body.focus();

if (isMock && new URLSearchParams(location.search).has("demo")) {
	const fire = (type, x, y) => canvas.dispatchEvent(new PointerEvent(type, { clientX: x, clientY: y, button: 0, bubbles: true, pointerId: 1 }));
	const key = (k, ctrl = false) => document.dispatchEvent(new KeyboardEvent("keydown", { key: k, ctrlKey: ctrl, bubbles: true }));
	const dragPath = (pts) => { fire("pointerdown", ...pts[0]); for (const p of pts.slice(1)) fire("pointermove", ...p); fire("pointerup", ...pts.at(-1)); };
	key("s"); key("3");
	dragPath([[1180, 330], [1700, 560]]);
	key("b"); key("1");
	dragPath([[1460, 380], [1248, 428]]);
	key("a"); key("2");
	dragPath([[900, 760], [1240, 470]]);
	key("p"); key("1");
	dragPath(Array.from({ length: 40 }, (_, i) => [300 + i * 12, 820 + Math.sin(i / 4) * 30]));
	key("h"); key("2");
	dragPath([[300, 900], [700, 902]]);
	key("b");
	dragPath([[100, 100], [102, 101]]);
	key("b");
	fire("pointerdown", 400, 300);
	fire("pointermove", 612, 348);
}
