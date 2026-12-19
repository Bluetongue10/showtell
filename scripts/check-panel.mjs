#!/usr/bin/env node
// The setup screen (what will record, the live preview, the source cards and window list, the rail of settings,
// the library drawer, keyboard and fit), the capsule's fallback and notice text, the review header, the draw
// surface's mapping from screen to video pixels, and the typeface of every window. Runs the UI on its browser mock in headless Chrome.
//   node scripts/check-panel.mjs [--shots dir] [ui-dir]   (default app/ui; --shots saves a screenshot per scenario)
import { join } from "node:path";
import { parseArgs } from "node:util";
import { runChecks } from "./headless.mjs";

const { values: opts, positionals } = parseArgs({ options: { shots: { type: "string" } }, allowPositionals: true });

// The mock's main display is 2880×1800 pixels, so each preset scales it differently.
const MOCK_SIZE = { native: "2880 × 1800", "1080p": "1920 × 1200", "720p": "1280 × 800" };
const MAIN = "Built-in Retina Display";
// Mock screen areas, as the preview asks for them.
const AREA = { d1: "0,0,1440,900", d2: "1440,0,2560,1440" };
// Every block of the setup screen that must not overlap another or leave the window.
const BLOCKS = ".stage-hd, .src-warn, .preview, .disp-cards > *, .sources > .win-slot, .sources > .region, .rail h2, #modes, #mode-about, #rows > *, .rail .opt, .rail .start, #summary";
// Labels that must show whole. Device names (.rs) are the system's data and may end in an ellipsis with a tooltip.
const LABELS = ".setup .nm, .setup .sc-dims, .setup .rn, .setup .rv, .setup .seg > button, .start-main, .setup .keys, #summary span, .setup .opt > .label, #mode-about, #cad-about, .live-badge, .src-dims, .appbar .libbtn, #engine";

await runChecks(positionals[0] ?? join(import.meta.dirname, "../app/ui"), async ({ base, check, send, evaluate, waitFor, screenshot }) => {
	await send("Page.enable");
	const viewport = (width, height) => send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
	const open = async (path, ready) => {
		const url = `${base}/${path}`;
		await send("Page.navigate", { url });
		await waitFor(`location.href === ${JSON.stringify(url)} && document.readyState === "complete" && ${ready}`, path);
		await evaluate("document.fonts.ready.then(() => true)");
	};
	const SETUP = `!!document.querySelector("#res-seg button") && !!document.querySelector("#summary div")`;
	const DRAW = `!!document.querySelector("#toolbar .on") && document.getElementById("shot").complete`;
	const shot = (name) => (opts.shots ? screenshot(join(opts.shots, name)) : null);
	const mock = (expr) => evaluate(`import("./mock.js").then((m) => ${expr})`);
	const sleep = (ms) => evaluate(`new Promise((r) => setTimeout(() => r(true), ${ms}))`);
	const settle = () => sleep(60);
	const click = (sel) => evaluate(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); el?.click(); return !!el; })()`);
	const saved = () => mock(`m.calls.filter((c) => c.cmd === "set_settings").map((c) => c.args.settings)`);
	const savedSources = async () => (await saved()).map((s) => s.source);
	const discoveries = () => mock(`m.calls.filter((c) => c.cmd === "list_sources").length`);
	const stills = () => mock(`m.stills`);
	const KEY = { Enter: ["Enter", 13, "\r"], Space: [" ", 32, " "], Escape: ["Escape", 27], Tab: ["Tab", 9], ArrowDown: ["ArrowDown", 40], ArrowUp: ["ArrowUp", 38], Home: ["Home", 36], End: ["End", 35] };
	const press = async (name) => {
		const [key, code, text] = KEY[name];
		await send("Input.dispatchKeyEvent", { type: "keyDown", key, code: name === "Space" ? "Space" : name, windowsVirtualKeyCode: code, ...(text ? { text } : {}) });
		await send("Input.dispatchKeyEvent", { type: "keyUp", key, code: name === "Space" ? "Space" : name, windowsVirtualKeyCode: code });
		await settle();
	};

	const res = () => evaluate(`(() => {
		const buttons = [...document.querySelectorAll("#res-seg button")];
		return { labels: buttons.map((b) => b.textContent), pressed: buttons.filter((b) => b.getAttribute("aria-pressed") === "true").map((b) => b.textContent) };
	})()`);
	const layout = () => evaluate(`(() => {
		const visible = (el) => !el.closest("[hidden]") && el.getClientRects().length > 0;
		const named = (el) => (el.id || el.className || el.tagName) + (el.innerText ? " '" + el.innerText.trim().split("\\n")[0].slice(0, 24) + "'" : "");
		const blocks = [...document.querySelectorAll(${JSON.stringify(BLOCKS)})].filter(visible).map((el) => ({ name: named(el), r: el.getBoundingClientRect() }));
		const hit = (a, b) => a.left < b.right - .5 && b.left < a.right - .5 && a.top < b.bottom - .5 && b.top < a.bottom - .5;
		const rail = document.querySelector(".rail"), main = document.querySelector("main");
		return {
			overlaps: blocks.flatMap((a, i) => blocks.slice(i + 1).filter((b) => hit(a.r, b.r)).map((b) => a.name + " / " + b.name)),
			outside: blocks.filter(({ r }) => r.left < 0 || r.top < 0 || r.right > innerWidth || r.bottom > innerHeight).map((b) => b.name),
			scrolls: rail.scrollHeight > rail.clientHeight + 1 || main.scrollHeight > main.clientHeight + 1,
			clipped: [...document.querySelectorAll(${JSON.stringify(LABELS)})].filter(visible).filter((el) => el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1 && getComputedStyle(el).overflow !== "visible").map((el) => el.textContent.trim()),
		};
	})()`);
	const fits = (l) => [...l.overlaps, ...l.outside, ...(l.scrolls ? ["the rail or page scrolls"] : []), ...l.clipped.map((c) => "clipped: " + c)];
	const seen = () => evaluate(`(() => {
		const pop = document.querySelector(".source-pop");
		const a = document.activeElement;
		const visible = (el) => !!el && !el.closest("[hidden]") && el.getClientRects().length > 0;
		const text = (el) => (visible(el) ? el.innerText.trim() : null);
		const win = document.getElementById("win-card");
		return {
			title: document.getElementById("src-title").textContent,
			dims: document.getElementById("src-dims").innerText.trim(),
			warn: text(document.getElementById("src-warn")),
			pressed: [...document.querySelectorAll('.sources [aria-pressed="true"], .sources .src-card.gone')].map((c) => c.dataset.pickDisplay ?? (c === win ? "window" : "gone:" + c.innerText.split("\\n")[0])),
			winCard: win.innerText.replace(/\\s+/g, " ").trim(),
			summary: document.querySelector("#summary div")?.textContent,
			summary2: document.querySelector("#summary div + div")?.textContent,
			open: visible(pop),
			popTitle: text(pop?.querySelector(".pop-title")),
			rows: pop ? [...pop.querySelectorAll("[data-pick-window]")].filter(visible).map((r) => r.dataset.pickWindow) : [],
			empty: text(pop?.querySelector(".source-empty")),
			notes: text(pop?.querySelector(".source-notes")),
			scroll: pop?.querySelector(".source-list")?.scrollTop ?? 0,
			focus: a.dataset.pickWindow ?? a.dataset.pickDisplay ?? a.dataset.act ?? a.dataset.mode ?? a.dataset.setting ?? a.tagName,
			focusSelected: a.getAttribute("aria-selected"),
			focusInPop: !!pop?.contains(a),
		};
	})()`);

	// 0. The rail offers the recording sizes and the summary says what records; the setup screen fits the window.
	await viewport(1280, 800);
	for (const mode of ["walkthrough", "meeting"]) {
		await open(`index.html?phase=idle&mode=${mode}`, SETUP);
		const p = await res();
		check(p.labels.join(" ") === "Native 1080p 720p", `${mode}: Resolution offers Native, 1080p and 720p (${p.labels.join(", ")})`);
		check(p.pressed.length === 1 && p.pressed[0] === "1080p", `${mode}: exactly one size is pressed and it is 1080p (${p.pressed.join(", ")})`);
		const v = await seen();
		check(v.summary === `${MAIN} · ${MOCK_SIZE["1080p"]} · 30 fps`, `${mode}: the summary shows the source and the 1080p output size (${v.summary})`);
		const l = await layout();
		check(l.overlaps.length === 0, `${mode} at 1280×800: no setup blocks overlap${l.overlaps.map((o) => ` [${o}]`).join("")}`);
		check(l.outside.length === 0 && !l.scrolls && l.clipped.length === 0, `${mode} at 1280×800: everything shows whole inside the window without scrolling${fits(l).map((o) => ` [${o}]`).join("")}`);
		const sel = await evaluate(`(() => { const on = [...document.querySelectorAll('.sources [aria-pressed="true"]')]; return { n: on.length, id: on[0]?.dataset.pickDisplay, border: on[0] && getComputedStyle(on[0]).borderTopColor }; })()`);
		check(sel.n === 1 && sel.id === "1" && sel.border === "rgb(206, 56, 27)", `${mode}: the chosen display is the one pressed card and wears the accent border (${JSON.stringify(sel)})`);
	}

	await open("index.html?phase=idle", SETUP);
	await shot("panel-default.png");
	await click('#res-seg [data-value="720p"]');
	let p = await res();
	check(p.pressed.length === 1 && p.pressed[0] === "720p", `clicking 720p presses it alone (${p.pressed.join(", ")})`);
	let v = await seen();
	check(v.summary === `${MAIN} · ${MOCK_SIZE["720p"]} · 30 fps`, `the summary shows the 720p output size at once (${v.summary})`);
	const savedRes = await evaluate(`import("./api.js").then((api) => api.invoke("get_setup")).then((s) => s.settings.resolution)`);
	check(savedRes === "720p", `the choice is saved through set_settings (${savedRes})`);
	let l = await layout();
	check(fits(l).length === 0, `720p at 1280×800: the layout still fits${fits(l).map((o) => ` [${o}]`).join("")}`);
	await shot("panel-resolution-720p.png");

	// 1. A saved display or window that is gone says so, keeps its saved name, and says what records instead.
	await open("index.html?phase=idle&sel=gonedisp", SETUP);
	v = await seen();
	check(v.warn === `Display "Dell U2720Q" is no longer connected; recording ${MAIN} instead.`, `gone display: the stage says it is gone and what records instead (${v.warn})`);
	check(v.dims === "Not connected" && v.pressed.join() === "gone:Dell U2720Q", `gone display: it is tagged "Not connected" and no connected display looks chosen (${v.dims}, ${v.pressed})`);
	check(v.title === "Dell U2720Q", `gone display: the title keeps the saved name (${v.title})`);
	check(v.summary.startsWith(`${MAIN} · `), `gone display: the summary names what will record (${v.summary})`);
	l = await layout();
	check(fits(l).length === 0, `gone display at 1280×800: the warning fits${fits(l).map((o) => ` [${o}]`).join("")}`);
	await shot("fix1-gone-display.png");
	await mock(`m.setSources({ displays: [{ id: "1", name: "${MAIN}", main: true, pixel_width: 2880, pixel_height: 1800 }, { id: "42", name: "Dell U2720Q", main: false, pixel_width: 2560, pixel_height: 1440 }] })`);
	await evaluate(`window.dispatchEvent(new Event("focus")), true`);
	await settle();
	v = await seen();
	check(v.warn === null && v.pressed.join() === "42" && v.title === "Dell U2720Q", `gone display: when it is plugged back in, the saved choice returns without a click (${v.pressed}, ${v.title})`);
	check((await savedSources()).length === 0, "gone display: nothing was saved on the user's behalf");

	await open("index.html?phase=idle&sel=gonewin", SETUP);
	v = await seen();
	check(v.warn === `Window "Zoom Meeting" is no longer open; recording ${MAIN} instead.` && v.dims === "Closed", `gone window: the stage says it is gone and what records instead (${v.warn}, ${v.dims})`);
	check(v.title === "Zoom — Zoom Meeting" && v.pressed.join() === "window" && v.winCard.includes("Closed"), `gone window: the Window card stays chosen and the saved name stays (${v.pressed}, ${v.title}, ${v.winCard})`);
	await shot("fix1-gone-window.png");
	await click('[data-pick-display="2"]');
	v = await seen();
	check(v.warn === null && v.pressed.join() === "2", `gone window: picking a display clears the warning (${v.pressed})`);

	// Window ids are reused, so the saved window is the one with the same id and the same app, as the backend decides it.
	const meant = [];
	for (const [source, win] of [
		[{ id: "4201", app: "Terminal", title: "zsh" }, { id: "4201", app: "Firefox", title: "Bank" }],
		[{ id: "4201", app: "Terminal", title: "zsh" }, { id: "4201", app: "terminal ", title: "vim" }],
		[{ id: "4201" }, { id: "4201", app: "Firefox", title: "Bank" }],
		[{ id: "0x1069", app: "Terminal" }, { id: "4201", app: "Terminal", title: "vim" }],
		[{ id: "4201", app: "Terminal" }, { id: "4202", app: "Terminal", title: "vim" }],
	]) {
		await open("index.html?phase=idle&keep", SETUP);
		await evaluate(`import("./api.js").then(async (api) => { const { settings } = await api.invoke("get_setup"); await api.invoke("set_settings", { settings: { ...settings, source: ${JSON.stringify({ kind: "window", ...source })} } }); return true; })`);
		await open("index.html?phase=idle&keep&again", SETUP);
		await mock(`m.setSources({ windows: [{ x: 0, y: 0, width: 900, height: 700, pixel_width: 900, pixel_height: 700, ...${JSON.stringify(win)} }] })`);
		await evaluate(`window.dispatchEvent(new Event("focus")), true`);
		await settle();
		v = await seen();
		await click("#win-card");
		const on = await evaluate(`!!document.querySelector('.source-opt[aria-selected="true"]')`);
		meant.push(v.warn && !on && v.dims === "Closed" && v.summary.startsWith(MAIN) ? "gone" : !v.warn && on && v.summary.startsWith(win.app.trim()) ? "found" : `${v.title} / ${v.warn} / ${on}`);
	}
	check(meant.join() === "gone,found,found,found,gone", `saved window: another app under the same id is not it; the same app in any case, a choice saved without an app and an id in hex are (${meant})`);
	await evaluate("sessionStorage.clear(), true");

	// 2. The saved source changes only when the user picks a card or a row.
	await open("index.html?phase=idle", SETUP);
	await click("#win-card");
	v = await seen();
	check(v.open && v.rows.join() === "4123,4188,4201", `clicking Window opens the window list (${v.rows})`);
	check(v.popTitle?.startsWith("Choose a window") && v.pressed.join() === "1", `while browsing, the list asks to choose a window and the saved display stays chosen (${v.popTitle}, ${v.pressed})`);
	check((await savedSources()).length === 0, "clicking Window saves nothing");
	await press("Escape");
	v = await seen();
	check(!v.open && v.pressed.join() === "1" && v.title === MAIN, `closing the list without a pick goes back to the saved display (${v.pressed}, ${v.title})`);
	check((await savedSources()).length === 0, "closing the window list saves nothing");
	await click("#win-card");
	await click('[data-pick-window="4201"]');
	const picked = await savedSources();
	check(picked.length === 1 && picked[0].kind === "window" && picked[0].id === "4201", `picking a row saves exactly that window (${JSON.stringify(picked)})`);
	v = await seen();
	check(v.title === "Terminal — zsh — cargo test" && v.summary === "Terminal — zsh — cargo test · 960 × 640 · 30 fps" && v.pressed.join() === "window", `the picked window shows on the stage, never upscaled under 1080p (${v.title} | ${v.summary})`);
	l = await layout();
	check(fits(l).length === 0, `window mode at 1280×800: the layout still fits${fits(l).map((o) => ` [${o}]`).join("")}`);
	await shot("panel-window-selected.png");

	await open("index.html?phase=idle&src=zero", SETUP);
	await click("#win-card");
	v = await seen();
	check(v.open && v.rows.length === 0 && /No open application windows/.test(v.empty ?? ""), `no windows: the list says so (${v.empty})`);
	await shot("fix2-no-windows.png");
	await evaluate("document.querySelector('.stage-hd').click(), true");
	await click('[data-setting="resolution"][data-value="720p"]');
	const zeroSaved = await savedSources();
	check(zeroSaved.length > 0 && zeroSaved.every((src) => src.kind === "display"), `no windows: the next settings click keeps the saved display, never an empty window (${JSON.stringify(zeroSaved)})`);
	v = await seen();
	check(v.summary.startsWith(`${MAIN} · `) && v.pressed.join() === "1", `no windows: the summary still names the display (${v.summary})`);

	// 3. Discovery reruns when the window list opens and on focus, in the idle phase only, and updates the list in place.
	await open("index.html?phase=idle&src=many", SETUP);
	await click("#win-card");
	await settle();
	await evaluate(`(() => { const list = document.querySelector(".source-list"); list.scrollTop = 400; document.querySelector('[data-pick-window="5012"]').focus(); document.querySelector(".setup").dataset.kept = "yes"; return true; })()`);
	const before = (await seen()).scroll;
	await mock(`m.invoke("list_sources").then((s) => m.setSources({ windows: [...s.windows, { id: "6000", app: "Figma", title: "New file", pixel_width: 1600, pixel_height: 1000 }] }))`);
	await evaluate(`window.dispatchEvent(new Event("focus")), true`);
	await settle();
	v = await seen();
	check(v.rows.length === 31 && v.rows.includes("6000"), `focus refresh: a window opened meanwhile appears in the open list (${v.rows.length} rows)`);
	check(v.open && v.scroll === before && before > 0, `focus refresh: the list stays open at the same scroll (${before} → ${v.scroll})`);
	check(v.focus === "5012", `focus refresh: focus stays on the same row (${v.focus})`);
	check(await evaluate(`document.querySelector(".setup").dataset.kept === "yes"`), "focus refresh: the setup screen is updated in place, not rebuilt");
	await shot("fix3-refreshed-list.png");
	await mock(`m.invoke("list_sources").then((s) => m.setSources({ windows: [...s.windows, { id: "6001", app: "Notes", title: "Shopping", pixel_width: 1200, pixel_height: 900 }] }))`);
	await press("Escape");
	await click("#win-card");
	await settle();
	v = await seen();
	check(v.rows.includes("6001"), `opening the window list rediscovers windows (${v.rows.length} rows)`);
	await press("Escape");
	await click('[data-act="start"]');
	await settle();
	const runs = await discoveries();
	await evaluate(`window.dispatchEvent(new Event("focus")), true`);
	await settle();
	check(await discoveries() === runs && (await evaluate(`document.body.innerText.includes("Starting")`)), "focus during the countdown does not rediscover sources");

	// 4. The window list opens right above its card and inside the window; the cards keep whole labels, at both sizes.
	for (const [w, h] of [[1280, 800], [960, 640]]) {
		await viewport(w, h);
		await open("index.html?phase=idle", SETUP);
		await click("#win-card");
		const r = await evaluate(`(() => {
			const b = document.getElementById("win-card").getBoundingClientRect(), p = document.querySelector(".source-pop").getBoundingClientRect();
			return { gap: Math.round(b.top - p.bottom), dx: Math.round(p.right - b.right), inside: p.top >= 0 && p.left >= 0 && p.bottom <= innerHeight && p.right <= innerWidth, p: [p.left, p.top, p.right, p.bottom].map(Math.round) };
		})()`);
		check(r.gap >= 0 && r.gap <= 8 && r.dx === 0, `window list at ${w}×${h}: opens right above the Window card (gap ${r.gap}px, offset ${r.dx}px)`);
		check(r.inside, `window list at ${w}×${h}: stays inside the window (${r.p})`);
		await shot(`fix4-window-list-${w}x${h}.png`);
		await press("Escape");
		const c = await evaluate(`(() => {
			const stage = document.querySelector(".stage").getBoundingClientRect();
			const cards = [...document.querySelectorAll(".disp-cards > *, .sources > .win-slot, .sources > .region")];
			const tops = new Set(cards.map((el) => Math.round(el.getBoundingClientRect().top)));
			const thumbs = [...document.querySelectorAll(".disp-cards .thumb")].filter((t) => t.getClientRects().length > 0).length;
			const inside = cards.every((el) => { const b = el.getBoundingClientRect(); return b.left >= stage.left && b.right <= stage.right && b.bottom <= stage.bottom; });
			return { rows: tops.size, thumbs, inside, names: [...document.querySelectorAll(".disp-cards .nm")].map((n) => n.textContent) };
		})()`);
		check(c.inside && c.names.join() === `${MAIN},Studio Display`, `cards at ${w}×${h}: a card for every display, inside the stage (${c.names})`);
		check(c.rows === 1 && (w === 1280 ? c.thumbs === 2 : true), `cards at ${w}×${h}: all sources sit in one row, with live thumbnails when they fit (${c.rows} row, ${c.thumbs} thumbnails)`);
	}
	await viewport(1280, 800);

	// 5. The keyboard reaches every row and never strands focus.
	await open("index.html?phase=idle&sel=w4188", SETUP);
	await evaluate(`document.getElementById("win-card").focus(), true`);
	await press("Enter");
	v = await seen();
	check(v.open && v.focus === "4188" && v.focusSelected === "true", `Enter on the Window card opens the list on the selected row (${v.focus})`);
	const roles = await evaluate(`[...document.querySelectorAll('.source-list')].every((l) => l.getAttribute("role") === "listbox" && [...l.children].every((c) => c.getAttribute("role") === "option" && c.hasAttribute("aria-selected")))`);
	check(roles, "every row in the listbox is an option with aria-selected");
	const walk = [];
	for (const k of ["ArrowDown", "ArrowDown", "Home", "End", "ArrowUp"]) { await press(k); walk.push((await seen()).focus); }
	check(walk.join() === "4201,4201,4123,4201,4188", `Down, Down, Home, End, Up move through the rows (${walk})`);
	await press("Escape");
	v = await seen();
	check(!v.open && v.focus === "toggle-windows", `Escape closes the list and returns focus to the Window card (${v.focus})`);
	await press("Enter");
	await press("ArrowDown");
	await press("Space");
	v = await seen();
	const kb = await savedSources();
	check(!v.open && v.focus === "toggle-windows" && kb.at(-1)?.id === "4201", `Space picks the focused row, saves it and returns focus to the Window card (${JSON.stringify(kb.at(-1))}, ${v.focus})`);
	await press("Enter");
	await press("Tab");
	v = await seen();
	check(!v.open && !v.focusInPop && v.focus !== "BODY", `Tab leaves the list, closes it and lands on the next control (${v.focus})`);
	await open("index.html?phase=idle", SETUP);
	await evaluate(`document.getElementById("win-card").focus(), true`);
	await press("Space");
	v = await seen();
	check(v.open && v.focus === "4123", `Space on the Window card opens the window list on its first row (${v.focus})`);
	await press("Escape");
	await evaluate(`document.activeElement.blur(), true`);
	const reached = [];
	for (let i = 0; i < 24; i++) {
		await press("Tab");
		reached.push(await evaluate(`(() => { const a = document.activeElement; return a.dataset.pickDisplay ? "display " + a.dataset.pickDisplay : a.dataset.act ?? a.dataset.mode ?? (a.dataset.setting ? a.dataset.setting + (a.dataset.value ? ":" + a.dataset.value : "") : a.className.split(" ")[0] || a.tagName); })()`));
	}
	const need = ["toggle-library", "expand-preview", "display 1", "display 2", "toggle-windows", "walkthrough", "meeting", "system_audio", "live", "screenshot_cadence:lite", "screenshot_cadence:balanced", "screenshot_cadence:heavy", "custom-cadence", "resolution:native", "resolution:1080p", "resolution:720p", "start"];
	check(need.every((n) => reached.includes(n)), `Tab reaches every setup control (missing: ${need.filter((n) => !reached.includes(n)).join(", ") || "none"})`);
	await shot("fix5-keyboard-focus.png");

	// 6. Discovery notes show in the list, and with no windows they explain why.
	await open("index.html?phase=idle&src=zero&notes", SETUP);
	await click("#win-card");
	v = await seen();
	check(v.notes === "Windows cannot be listed because xprop is not installed." && v.empty !== null, `discovery notes show under the empty list (${v.notes})`);
	await shot("fix6-notes.png");

	// Window titles come from other apps: they render as text.
	await open("index.html?phase=idle&src=long", SETUP);
	await click("#win-card");
	check(await evaluate(`!window.pwned && !document.querySelector(".source-pop img") && document.querySelector('[data-pick-window="7004"]').innerText.includes("<img")`), "a window title with markup shows as text");

	// 9. Region looks unavailable at rest, says why, and does nothing.
	await open("index.html?phase=idle", SETUP);
	const region = await evaluate(`(() => {
		const region = document.querySelector(".sources .region"), win = document.getElementById("win-card");
		const lum = (el) => { const [r, g, b] = getComputedStyle(el).color.match(/[\\d.]+/g).map(Number); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
		region.click();
		return { text: region.innerText.replace(/\\s+/g, " ").trim(), why: region.title, lighter: lum(region.querySelector(".nm")) - lum(win.querySelector(".nm")), disabled: region.getAttribute("aria-disabled"), opened: !!document.querySelector(".source-pop:not([hidden])") };
	})()`);
	check(region.text === "Region Not yet" && /not in this build/.test(region.why) && region.lighter > 65 && region.disabled === "true", `Region reads "${region.text}", says why on hover, is visibly fainter than Window (+${Math.round(region.lighter)}) and is marked disabled`);
	check(!region.opened && (await savedSources()).length === 0, "clicking Region opens nothing and saves nothing");

	// 10. The live preview: the source that would record refreshes about once a second, other displays far less,
	// one request at a time per source, and nothing is asked for while recording, hidden, or off the setup screen.
	/** Moves the page's clock ahead, so its timers come due without the wait. */
	const skip = `(ms) => { const now = performance.now.bind(performance); performance.now = () => now() + ms; return true; }`;
	const inFlightOk = (log) => {
		const by = Object.groupBy(log, (s) => s.area);
		return Object.values(by).every((xs) => xs.every((s, i) => i === 0 || s.start >= xs[i - 1].end));
	};
	await open("index.html?phase=idle", SETUP);
	await sleep(3600);
	let log = await stills();
	const live = log.filter((s) => s.area === AREA.d1), other = log.filter((s) => s.area === AREA.d2);
	check(live.length >= 3 && live.length <= 5, `preview: the chosen display is grabbed about once a second (${live.length} in 3.6 s)`);
	check(inFlightOk(log), "preview: never more than one request in flight per source");
	check(other.length === 1 && other[0].maxEdge === 240, `preview: the other display's thumbnail refreshes far less often, at thumbnail size (${other.length} in 3.6 s, ${other[0]?.maxEdge}px)`);
	check(live.every((s) => s.maxEdge >= 320 && s.maxEdge <= 1600 && s.maxEdge % 160 === 0), `preview: the live still is sized to the preview, not the screen (${[...new Set(live.map((s) => s.maxEdge))]}px)`);
	const pv = await evaluate(`(() => {
		const img = document.getElementById("live-img"), badge = document.getElementById("live-badge");
		return { shown: !img.hidden && img.complete && img.naturalWidth > 0, ph: document.getElementById("shot-ph").hidden, badge: badge.textContent, thumb: !!document.querySelector('[data-still="display:2"]').getAttribute("src") };
	})()`);
	check(pv.shown && pv.ph && pv.badge === "Live preview" && pv.thumb, `preview: the stage shows the still, badged "Live preview", and the other card has its thumbnail (${JSON.stringify(pv)})`);
	const shownLive = () => evaluate(`(async () => { const img = document.getElementById("live-img"); await img.decode(); return img.src; })()`);
	const answered = live.filter((s) => s.tag), pictures = answered.map((s) => s.image).filter(Boolean);
	check(!live[0].known && answered.every((s, i) => i === 0 || s.known === answered[i - 1].tag), "preview: each request names the still it already has");
	check(pictures.length >= 2 && answered.length > pictures.length && (await shownLive()) === pictures.at(-1), `preview: the stage shows the newest picture, and an answer without an image keeps it (${answered.map((s) => s.image?.split("look=")[1] ?? "same").join(", ")}; shows ${(await shownLive()).split("look=")[1]})`);
	await shot("preview-live.png");
	let t0 = await evaluate("performance.now()");
	await click('[data-pick-display="2"]');
	await sleep(2200);
	log = (await stills()).filter((s) => s.start > t0);
	check(log.filter((s) => s.area === AREA.d2 && s.maxEdge > 240).length >= 2, `preview: picking another display moves the live refresh to it (${log.map((s) => s.area + "@" + s.maxEdge)})`);
	await click('[data-act="start"]');
	t0 = await evaluate("performance.now()");
	await sleep(2000);
	log = (await stills()).filter((s) => s.start > t0);
	check(log.length === 0, `preview: nothing is grabbed once recording starts (${log.length})`);

	await open("index.html?phase=idle", SETUP);
	await sleep(400);
	await evaluate(`Object.defineProperty(document, "visibilityState", { get: () => window.fakeHidden ? "hidden" : "visible", configurable: true }), window.fakeHidden = true, document.dispatchEvent(new Event("visibilitychange")), true`);
	t0 = await evaluate("performance.now()");
	await sleep(2000);
	log = (await stills()).filter((s) => s.start > t0);
	check(log.length === 0, `preview: nothing is grabbed while the window is hidden (${log.length})`);
	await evaluate(`window.fakeHidden = false, document.dispatchEvent(new Event("visibilitychange")), true`);
	await sleep(300);
	log = (await stills()).filter((s) => s.start > t0);
	check(log.length >= 1, `preview: it resumes as soon as the window shows again (${log.length})`);

	// The backend grabs two stills at once, so with several monitors the page takes turns and no card stays blank.
	const thumbs = () => evaluate(`[...document.querySelectorAll(".disp-cards .thumb")].map((t) => t.dataset.still.split(":")[1] + (t.complete && t.naturalWidth > 0 && t.getClientRects().length ? "" : " blank")).join()`);
	await viewport(1700, 900);
	for (const [src, want] of [["three", "1,2,3"], ["four", "DP-1,DP-2,DP-3,HDMI-1"]]) {
		await open(`index.html?phase=idle&src=${src}`, SETUP);
		await sleep(1500);
		log = await stills();
		check((await thumbs()) === want && log.every((s) => !s.refused), `preview with ${src} monitors: every card has its thumbnail within 1.5 s, and no request is refused (${await thumbs()}; ${log.filter((s) => s.refused).length} refused)`);
	}
	// Something else takes both slots for 400 ms just as the cards are due.
	t0 = await evaluate("performance.now()") + 15000;
	await mock(`(async () => { for (let i = 0; i < 4; i++) { const two = [1, 2].map(() => m.invoke("preview_source", { area: [9, 9, 9, 9], maxEdge: 240 }).catch(() => {})); if (!i) (${skip})(15000); await Promise.all(two); } return true; })()`);
	await sleep(2000);
	const turns = Object.values(Object.groupBy((await stills()).filter((s) => s.start >= t0 && s.maxEdge === 240 && s.area !== "9,9,9,9"), (s) => s.area));
	check(turns.length === 3 && turns.some((xs) => xs[0].refused) && turns.every((xs) => !xs.at(-1).refused && xs.length <= 3), `preview: a card refused because the backend was busy is asked for again in about a second, not 15 (${turns.map((xs) => xs.map((s) => (s.refused ? "refused" : "ok")).join(" then ")).join("; ")})`);
	await viewport(1280, 800);

	await open("index.html?phase=review", `!!document.querySelector(".rv-title")`);
	await sleep(1500);
	check((await stills()).length === 0, "preview: nothing is grabbed off the setup screen");

	await open("index.html?phase=idle&preview=off", SETUP);
	await sleep(2000);
	const off = await evaluate(`(() => ({
		ph: document.getElementById("shot-ph").innerText.replace(/\\s+/g, " ").trim(),
		img: document.getElementById("live-img").hidden,
		badge: document.getElementById("live-badge").textContent,
		thumbs: [...document.querySelectorAll(".thumb")].filter((t) => t.getClientRects().length > 0).length,
	}))()`);
	check(off.img && off.ph === `${MAIN} Live preview is not available on this system yet.` && off.badge === "No live preview" && off.thumbs === 0, `preview unavailable: a still card names the source and says why, with no empty thumbnails (${JSON.stringify(off)})`);
	check((await stills()).length <= 2, `preview unavailable: it stops asking after the first answer (${(await stills()).length} requests)`);
	await shot("preview-unavailable.png");

	await open("index.html?phase=idle&preview=fail", SETUP);
	await sleep(3000);
	const fail = await evaluate(`({ ph: document.getElementById("shot-ph").innerText, badge: document.getElementById("live-badge").textContent })`);
	log = (await stills()).filter((s) => s.area === AREA.d1);
	check(fail.badge === "Preview failed" && fail.ph.includes("Cannot open display") && fail.ph.includes("Trying again"), `preview failed: the badge and the card say what went wrong and that it retries (${fail.badge} | ${fail.ph.replace(/\n/g, " ")})`);
	check(log.length === 1, `preview failed: retries back off instead of grabbing every second (${log.length} in 3 s)`);

	// Each source fails on its own: the stage speaks for the source it shows, whatever happens to another monitor's card.
	const watch = async (ms) => {
		await evaluate(`(() => { window.said = []; const look = () => { const now = document.getElementById("live-badge").textContent + " | " + (document.getElementById("shot-ph").hidden ? "picture" : document.getElementById("shot-ph").innerText.replace(/\\s+/g, " ").trim()); if (window.said.at(-1) !== now) window.said.push(now); }; look(); new MutationObserver(look).observe(document.querySelector(".preview"), { subtree: true, childList: true, attributes: true, characterData: true }); return true; })()`);
		await sleep(ms);
		await evaluate(`(${skip})(20000)`);
		await sleep(ms);
		return evaluate("window.said");
	};
	await open(`index.html?phase=idle&failarea=${AREA.d2}`, SETUP);
	await sleep(400);
	let said = await watch(1500);
	const asks = (await stills()).filter((s) => s.area === AREA.d2).length;
	check(asks === 2 && said.join() === "Live preview | picture", `preview: a monitor whose thumbnail fails leaves the working preview's badge alone (${asks} failed thumbnails; ${said.join(" → ")})`);
	await open(`index.html?phase=idle&failarea=${AREA.d1}`, SETUP);
	await sleep(400);
	said = await watch(1500);
	check(said.length === 1 && said[0].startsWith("Preview failed | ") && said[0].includes("outside the screen") && (await thumbs()).endsWith("2"), `preview: a failed preview keeps saying why while another monitor's thumbnail works (${said.join(" → ")}; thumbnails ${await thumbs()})`);
	await click('[data-pick-display="2"]');
	await sleep(400);
	check((await evaluate(`document.getElementById("live-badge").textContent`)) === "Live preview", "preview: picking the monitor that works clears the failure at once");

	// A chosen window that moves or closes without the panel getting focus: the preview follows, and the stage says when it is gone.
	const WIN = `{ id: "4201", app: "Terminal", title: "zsh — cargo test", width: 960, height: 640, pixel_width: 960, pixel_height: 640 }`;
	const liveAreas = async () => [...new Set((await stills()).filter((s) => s.start > t0 && s.maxEdge > 240).map((s) => s.area))];
	await open("index.html?phase=idle&sel=w4201&frozen", SETUP);
	await sleep(400);
	await evaluate(`(${skip})(3000)`);
	await sleep(800);
	const quiet = [await discoveries()];
	await sleep(3500);
	quiet.push(await discoveries());
	await evaluate(`(${skip})(12000)`);
	await sleep(800);
	quiet.push(await discoveries());
	check(quiet[1] === quiet[0] && quiet[2] === quiet[1] + 1, `preview of a window: while the screen stays the same, the sources are listed only every 15 s, for a change out of sight (${quiet})`);
	t0 = await evaluate("performance.now()");
	await mock(`m.setSources({ windows: [{ ...${WIN}, x: 900, y: 200 }] })`);
	await sleep(3000);
	check((await liveAreas()).at(-1) === "900,200,960,640", `preview of a window: it follows a window that moved, within 3 s and without focus (${(await liveAreas()).join(" → ")})`);
	await evaluate(`(${skip})(3000)`);
	await sleep(400);
	await click('[data-act="expand-preview"]');
	t0 = await evaluate("performance.now()");
	await mock(`m.setSources({ windows: [] })`);
	await sleep(3000);
	v = await seen();
	check(v.warn === `Window "Terminal — zsh — cargo test" is no longer open; recording ${MAIN} instead.`, `preview of a window: when it closes, the stage says so without focus, even with the preview enlarged (${v.warn})`);
	check((await liveAreas()).at(-1) === AREA.d1, `preview of a window: once it closes, the preview shows what records instead (${(await liveAreas()).join(" → ")})`);
	await press("Escape");
	v = await seen();
	check(v.dims === "Closed" && v.winCard === "Terminal Closed", `preview of a window: its card and the stage are tagged Closed (${v.dims}, ${v.winCard})`);

	// Listing starts processes, so its pace is limited, and a row never moves from under the pointer.
	await open("index.html?phase=idle&sel=w4201", SETUP);
	await sleep(400);
	let listedBefore = await discoveries();
	await sleep(6500);
	const busy = await discoveries() - listedBefore;
	check(busy >= 1 && busy <= 3, `preview of a window: on a screen that keeps changing, the sources are listed at most every 3 s (${busy} in 6.5 s)`);
	await click("#win-card");
	await settle();
	listedBefore = await discoveries();
	await evaluate(`(${skip})(20000)`);
	await sleep(1500);
	check(await discoveries() === listedBefore, "window list: while it is open, nothing but Refresh and focus lists the windows again");
	await press("Escape");
	await sleep(400);
	check(await discoveries() === listedBefore + 1, "window list: once it closes, the overdue listing runs");
	await open("index.html?phase=idle", SETUP);
	await evaluate(`(${skip})(20000)`);
	await sleep(1500);
	check(await discoveries() === 0, "preview of a monitor: the sources are never listed on a timer");

	// 11. Enlarging the preview and the library drawer, both closed with Escape back to their buttons.
	await open("index.html?phase=idle", SETUP);
	const width = () => evaluate(`document.querySelector(".preview").getBoundingClientRect().width`);
	const small = await width();
	await click('[data-act="expand-preview"]');
	const big = await evaluate(`(() => { const b = document.querySelector('[data-act="expand-preview"]'); return { w: document.querySelector(".preview").getBoundingClientRect().width, rail: document.querySelector(".rail").getClientRects().length, pressed: b.getAttribute("aria-pressed"), label: b.getAttribute("aria-label") }; })()`);
	check(big.w > small + 200 && big.rail === 0 && big.pressed === "true" && big.label === "Shrink the preview", `enlarge: the preview takes the rail's room and the button says it shrinks (${Math.round(small)} → ${Math.round(big.w)}px)`);
	await shot("preview-enlarged.png");
	await press("Escape");
	v = await seen();
	check(v.focus === "expand-preview" && (await width()) === small, `enlarge: Escape puts the preview back and focus on its button (${v.focus})`);

	const lib = () => evaluate(`(() => {
		const d = document.getElementById("library-drawer"), b = document.querySelector('[data-act="toggle-library"]'), r = d.getBoundingClientRect(), imp = d.querySelector('[data-act="import"]').getBoundingClientRect();
		return { open: !d.hidden && r.width > 0, expanded: b.getAttribute("aria-expanded"), count: document.getElementById("lib-count").hidden ? null : document.getElementById("lib-count").textContent, items: d.querySelectorAll(".rec-item").length, empty: d.querySelector(".empty")?.textContent ?? null, focus: document.activeElement.dataset.path ? "item" : document.activeElement.dataset.act ?? document.activeElement.tagName, importInside: imp.top >= 0 && imp.bottom <= innerHeight && imp.right <= innerWidth };
	})()`);
	let lb = await lib();
	check(!lb.open && lb.expanded === "false" && lb.count === "5", `library: the header button shows 5 recordings and the drawer starts closed (${lb.count})`);
	await click('[data-act="toggle-library"]');
	lb = await lib();
	check(lb.open && lb.expanded === "true" && lb.items === 5 && lb.focus === "item", `library: the button opens the drawer with focus on the first recording (${lb.items} items, focus ${lb.focus})`);
	check(lb.importInside, "library: Import video and transcript sits inside the drawer, in view");
	await shot("library-open.png");
	await press("Escape");
	lb = await lib();
	check(!lb.open && lb.focus === "toggle-library", `library: Escape closes the drawer and returns focus to its button (${lb.focus})`);
	const firstItem = await evaluate(`document.activeElement.dataset.path ?? document.querySelector(".rec-item").dataset.path`);
	await mock(`void m.library.unshift({ ...m.library[0], path: "/tmp/from-the-cli.showtell", title: "Added by the CLI" })`);
	await click('[data-act="toggle-library"]');
	await settle();
	lb = await lib();
	const added = await evaluate(`({ first: document.querySelector(".rec-item .tt").textContent, focus: document.activeElement.dataset.path })`);
	check(lb.items === 6 && lb.count === "6" && added.first === "Added by the CLI" && added.focus === firstItem, `library: opening the drawer shows a recording added from outside the app, and keeps the focus (${lb.items} items, ${JSON.stringify(added)})`);
	await click('#library-drawer [data-act="import"]');
	const dialog = () => evaluate(`({ open: !!document.querySelector("#modal.open input[name=video]"), says: document.querySelector("#modal .body")?.innerText.split("\\n")[0], focus: document.activeElement.name, bad: [...document.querySelectorAll('#modal [aria-invalid="true"]')].map((i) => i.name).join(), toast: document.querySelector(".toast")?.textContent ?? null })`);
	const imports = () => mock(`m.calls.filter((c) => c.cmd === "import_media").map((c) => c.args)`);
	let dlg = await dialog();
	check(dlg.open && dlg.focus === "video", "library: Import opens the import dialog");
	const wrong = `/tmp/broken-${"long-name-".repeat(16)}.mp4`;
	await send("Input.insertText", { text: wrong });
	await evaluate(`document.querySelector("#modal input[name=transcript]").value = "/tmp/call.vtt"`);
	await press("Enter");
	await waitFor(`!!document.querySelector("#modal .rfail")?.textContent`, "the import dialog to say why it failed");
	const refusal = await evaluate(`(() => {
		const p = document.querySelector("#modal .rfail"), box = p.getBoundingClientRect(), dlg = document.querySelector("#modal .retro").getBoundingClientRect();
		return { says: p.textContent, whole: p.scrollWidth <= p.clientWidth && p.scrollHeight <= p.clientHeight, inside: box.left >= dlg.left && box.right <= dlg.right && dlg.top >= 0 && dlg.bottom <= innerHeight, kept: document.querySelector("#modal input[name=video]").value, again: !document.querySelector('#modal [data-act="import"]').disabled, focus: document.activeElement.name, toast: document.querySelector(".toast")?.textContent ?? null };
	})()`);
	check(/is not a video that can be read/.test(refusal.says) && refusal.says.includes(wrong.split("/").pop()) && refusal.whole && refusal.inside && refusal.toast === null, `import: a failure is said in full inside the dialog, for which file (${JSON.stringify(refusal)})`);
	check(refusal.kept === wrong && refusal.again && refusal.focus === "video", "import: after a failure the dialog stays, with its paths, ready to correct");
	await shot("import-failed.png");
	await evaluate(`document.querySelectorAll("#modal input").forEach((i) => { i.value = ""; })`);
	await mock(`m.calls.splice(0)`);
	await send("Input.insertText", { text: "/tmp/call.mp4" });
	await press("Enter");
	dlg = await dialog();
	check(dlg.open && dlg.bad === "transcript" && dlg.focus === "transcript" && dlg.toast === null && /Both files are needed/.test(dlg.says) && (await imports()).length === 0, `import: with one file missing it asks for that file and sends nothing (${JSON.stringify(dlg)}, ${JSON.stringify(await imports())})`);
	await send("Input.insertText", { text: "/tmp/call.vtt" });
	dlg = await dialog();
	check(dlg.bad === "", "import: typing the missing file clears its mark");
	await press("Enter");
	await press("Escape");
	const button = await evaluate(`(({ textContent: says, disabled }) => ({ says, disabled }))(document.querySelector('#modal.open [data-act="import"]'))`);
	check(button.says === "Importing…" && button.disabled, `import: until it is done the dialog stays and says so (${JSON.stringify(button)})`);
	await waitFor(`!!document.querySelector(".rv-title")`, "the imported bundle to open in review");
	check(JSON.stringify(await imports()) === `[{"video":"/tmp/call.mp4","transcript":"/tmp/call.vtt"}]`, `import: both files go to the backend as text, and the new bundle opens (${JSON.stringify(await imports())})`);
	await open("index.html?phase=idle", SETUP);
	await click('[data-act="toggle-library"]');
	await click(".rec-item");
	await settle();
	const opened = await mock(`m.calls.filter((c) => c.cmd === "open_bundle").map((c) => c.args.path)`);
	check(opened.length === 1 && opened[0].endsWith("checkout-sync.showtell") && !(await lib()).open, `library: clicking a recording opens it in review and closes the drawer (${opened})`);
	await open("index.html?phase=idle&lib=empty", SETUP);
	await click('[data-act="toggle-library"]');
	lb = await lib();
	check(lb.count === null && /^No recordings yet/.test(lb.empty ?? ""), `library: with no recordings the count hides and the drawer says where they will land (${lb.empty})`);

	// 12. The rail: modes, toggles, the real shortcut and honest wording.
	await open("index.html?phase=idle", SETUP);
	await click('[data-mode="meeting"]');
	const m = (await saved()).at(-1);
	v = await seen();
	const about = await evaluate(`document.getElementById("mode-about").textContent`);
	check(m?.mode === "meeting" && m.system_audio && m.live && about.startsWith("Both sides of a call") && v.summary2 === "Mic + system audio · live transcript", `Meeting saves the mode with system audio and live transcript on, and the rail says so (${about} | ${v.summary2})`);
	check(await evaluate(`!!document.querySelector('#rows [data-setting="overlay_layout"][aria-pressed="true"]')`), "with live transcript on, its layout choice shows under it");
	await click('[data-setting="system_audio"]');
	v = await seen();
	check((await saved()).at(-1)?.system_audio === false && v.summary2 === "Mic · live transcript", `the System audio switch saves and the summary follows (${v.summary2})`);
	const keys = await evaluate(`[...document.querySelectorAll('[data-act="start"] .kbd')].map((k) => k.textContent).join(" ")`);
	const want = await evaluate(`import("./api.js").then((api) => api.invoke("get_setup")).then((s) => s.shortcuts.find((x) => x.action === "toggle").keys.join(" "))`);
	check(keys === want, `Start recording shows the real start shortcut (${keys})`);
	const words = await evaluate(`({ mac: /\\bMac\\b/.test(document.body.innerText), here: document.querySelector('[data-setting="live"]').closest(".rrow").innerText.includes("On this device") })`);
	check(!words.mac && words.here, "on Linux the setup screen never says Mac and the transcript says it stays on this device");

	await viewport(960, 640);
	for (const mode of ["walkthrough", "meeting"]) {
		await open(`index.html?phase=idle&mode=${mode}`, SETUP);
		l = await layout();
		check(l.overlaps.length === 0, `${mode} at 960×640: no setup blocks overlap${l.overlaps.map((o) => ` [${o}]`).join("")}`);
		check(l.outside.length === 0 && !l.scrolls && l.clipped.length === 0, `${mode} at 960×640: everything needed to start shows whole without scrolling${fits(l).map((o) => ` [${o}]`).join("")}`);
		await shot(`panel-${mode}-960x640.png`);
	}

	// A window's name comes from another app and can be any length: no card leaves the stage, open or closed.
	const LONG = "Refactor the capture pipeline so drawings stay aligned by dev · Pull Request #4821 · org/repo - Google Chrome";
	for (const [w, h] of [[960, 640], [1280, 800]]) for (const app of ["Google-chrome", ""]) {
		await viewport(w, h);
		await open("index.html?phase=idle&mode=meeting", SETUP);
		await mock(`m.setSources({ windows: [{ id: "9", app: "${app}", title: "${LONG}", x: 0, y: 0, width: 1600, height: 1000, pixel_width: 1600, pixel_height: 1000 }] })`);
		const spots = [];
		for (const left of [null, "[]"]) {
			if (left) await mock(`m.setSources({ windows: ${left} })`);
			await evaluate(`window.dispatchEvent(new Event("focus")), true`);
			await settle();
			if (!left) { await click("#win-card"); await click('[data-pick-window="9"]'); }
			spots.push(await evaluate(`(() => { const edge = (s) => Math.round(document.querySelector(s).getBoundingClientRect().right); const stage = document.querySelector(".stage"); return { name: document.querySelector("#win-card .nm").textContent, card: edge("#win-card"), region: edge(".sources .region"), stage: edge(".stage") - parseFloat(getComputedStyle(stage).paddingRight), gone: document.getElementById("win-card").classList.contains("gone") }; })()`));
		}
		check(spots.every((x, i) => x.gone === !!i && x.name === (app || LONG) && Math.max(x.card, x.region) <= x.stage), `cards at ${w}×${h}: a window with a ${LONG.length}-character title${app ? "" : " and no app name"} stays on the stage, open and closed (${spots.map((x) => `${x.name.slice(0, 14)} ends at ${x.card} of ${x.stage}`).join("; ")})`);
		if (w === 960) await shot(`card-long-title-${app || "no-app"}.png`);
	}

	// 13. Screenshot cadence: each choice is saved as the string the backend takes, whatever is typed for Custom.
	const cadence = () => evaluate(`(() => {
		const about = document.getElementById("cad-about"), pop = document.getElementById("cad-pop"), field = document.getElementById("cad-secs"), a = document.activeElement;
		return {
			pressed: [...document.querySelectorAll('#cad-seg [aria-pressed="true"]')].map((b) => b.textContent),
			value: document.getElementById("cad-value").textContent,
			about: about.hidden ? null : about.innerText.trim(),
			summary: document.querySelector("#summary div:last-child").textContent,
			open: !pop.hidden, expanded: document.getElementById("cad-custom").getAttribute("aria-expanded"),
			field: field.value, invalid: field.getAttribute("aria-invalid"), note: document.getElementById("cad-note").textContent,
			focus: a.id || a.dataset.value || a.dataset.act || a.tagName, toast: document.querySelector(".toast")?.textContent ?? null,
		};
	})()`);
	const savedCadences = async () => (await saved()).map((s) => s.screenshot_cadence);
	const type = async (text) => {
		await evaluate(`document.getElementById("cad-secs").select(), true`);
		if (text === "") await send("Input.dispatchKeyEvent", { type: "keyDown", key: "Backspace", code: "Backspace", windowsVirtualKeyCode: 8 });
		for (const ch of text) await send("Input.dispatchKeyEvent", { type: "char", text: ch });
		await settle();
	};
	const reload = async () => {
		await evaluate("window.before = true");
		await send("Page.reload");
		await waitFor(`!window.before && document.readyState === "complete" && ${SETUP}`, "the reload");
	};
	const CHOICES = [
		["lite", "Lite", "2s", "A 2s probe. Skips screens you only pass through."],
		["balanced", "Balanced", "0.5s", "A 0.5s probe. Good for most walkthroughs."],
		["heavy", "Heavy", "0.25s", "A 0.25s probe. For fast clicking, up to 40 frames."],
	];
	await viewport(1280, 800);
	await open("index.html?phase=idle", SETUP);
	let c = await cadence();
	check(c.pressed.join() === "Balanced" && c.value === "0.5s" && c.about === CHOICES[1][3], `cadence: Balanced is the default (${c.pressed}, ${c.value}, ${c.about})`);
	for (const [id, label, value, about] of CHOICES) {
		await open("index.html?phase=idle&keep", SETUP);
		await click(`#cad-seg [data-value="${id}"]`);
		c = await cadence();
		check(c.pressed.join() === label && c.value === value && c.about === about && c.summary === `${label} · ${value} cadence`, `cadence ${label}: it alone is pressed, and the value, hint and summary follow (${c.pressed} | ${c.value} | ${c.about} | ${c.summary})`);
		const sent = await savedCadences();
		check(sent.length === 1 && sent[0] === id, `cadence ${label}: saved as ${JSON.stringify(id)} (${JSON.stringify(sent)})`);
		await reload();
		c = await cadence();
		check(c.pressed.join() === label && c.value === value, `cadence ${label}: still chosen after a reload (${c.pressed}, ${c.value})`);
	}

	await open("index.html?phase=idle&keep", SETUP);
	await evaluate(`document.getElementById("cad-custom").focus(), true`);
	await press("Enter");
	c = await cadence();
	check(c.open && c.expanded === "true" && c.focus === "cad-secs" && c.field === "1.5" && c.pressed.join() === "Custom" && (await savedCadences()).join() === "1.5", `cadence Custom: Enter picks it at 1.5 s and puts focus in its field (${c.focus}, ${c.field}, ${await savedCadences()})`);
	await shot("cadence-custom-open.png");
	await type("3.25");
	c = await cadence();
	check((await savedCadences()).at(-1) === "3.25" && c.value === "3.25s" && c.summary === "Custom · 3.25s cadence" && c.about === "A 3.25s probe. Choose 0.2 to 10 seconds.", `cadence Custom: a typed 3.25 is saved as "3.25" and the rail follows (${JSON.stringify((await savedCadences()).at(-1))}, ${c.value}, ${c.about})`);
	await press("ArrowUp");
	check((await savedCadences()).at(-1) === "3.3", `cadence Custom: the Up arrow steps it (${(await savedCadences()).at(-1)})`);
	await press("Enter");
	c = await cadence();
	check(!c.open && c.focus === "cad-custom", `cadence Custom: Enter closes the field and returns focus to Custom (${c.focus})`);
	await reload();
	c = await cadence();
	check(c.pressed.join() === "Custom" && c.value === "3.3s", `cadence Custom: still 3.3 s after a reload (${c.pressed}, ${c.value})`);
	await click("#cad-custom");
	for (const [typed, want, note] of [["0", "0.2", "0.2s is the shortest."], ["0.1", "0.2", "0.2s is the shortest."], ["-4", "0.2", "0.2s is the shortest."], ["10.5", "10", "10s is the longest."], ["60", "10", "10s is the longest."], ["1e9", "10", "10s is the longest."], ["", "10", "Type a number. Still 10s."], ["abc", "10", "Type a number. Still 10s."], ["0.333", "0.33", "0.2 to 10. Below 0.5, up to 40 frames."], ["10", "10", "0.2 to 10. Below 0.5, up to 40 frames."], ["0.2", "0.2", "0.2 to 10. Below 0.5, up to 40 frames."]]) {
		if (typed === "abc") await type("");
		await type(typed);
		c = await cadence();
		const kept = await evaluate(`import("./api.js").then((api) => api.invoke("get_setup")).then((s) => s.settings.screenshot_cadence)`);
		check(kept === want && c.value === `${want}s` && c.note === note && c.invalid === String(note.endsWith("est.") || note.startsWith("Type")), `cadence Custom: typing ${JSON.stringify(typed)} leaves ${kept} s saved and says "${c.note}"`);
	}
	for (const [typed, want] of [["0,5", "0.5"], ["1,5", "1.5"], ["0,25", "0.25"], [",5", "0.5"], ["0.5", "0.5"]]) {
		await type(typed);
		c = await cadence();
		check(c.field === typed && (await savedCadences()).at(-1) === want && c.value === `${want}s` && c.invalid === "false", `cadence Custom: typing ${JSON.stringify(typed)} saves ${JSON.stringify((await savedCadences()).at(-1))} and the rail shows ${c.value}`);
	}
	for (const [typed, want] of [["1,2,3", "1.2"], ["1.5x", "1.5"], [" ", "1.5"]]) {
		await type(typed);
		c = await cadence();
		check((await savedCadences()).at(-1) === want && c.note === `Type a number. Still ${want}s.` && c.invalid === "true", `cadence Custom: typing ${JSON.stringify(typed)} keeps the last number and says so (${(await savedCadences()).at(-1)}, "${c.note}")`);
	}
	const steps = [];
	for (const [typed, ...keys] of [["0,25", "ArrowUp", "ArrowUp"], ["3.25", "ArrowDown"], ["0.3", "ArrowDown", "ArrowDown"], ["9.95", "ArrowUp", "ArrowUp"], ["60", "ArrowDown"], ["1.1", "ArrowUp"], ["x", "ArrowDown"]]) {
		await type(typed);
		for (const k of keys) { await press(k); c = await cadence(); steps.push(c.field === (await savedCadences()).at(-1) ? c.field : `${c.field}/${(await savedCadences()).at(-1)}`); }
	}
	const now = await evaluate(`(() => { const f = document.getElementById("cad-secs"); return [f.getAttribute("role"), f.ariaValueNow, f.ariaValueMin, f.ariaValueMax].join(); })()`);
	check(steps.join() === "0.3,0.4,3.2,0.2,0.2,10,10,10,1.2,1.1" && now === "spinbutton,1.1,0.2,10", `cadence Custom: the arrow keys go to the next tenth inside the limits, and screen readers hear the value (${steps}; ${now})`);
	await type("0.2");
	await press("Escape");
	const sent = await savedCadences();
	const valid = (v) => typeof v === "string" && (["lite", "balanced", "heavy"].includes(v) || (/^\d+(\.\d+)?$/.test(v) && Number(v) >= 0.2 && Number(v) <= 10));
	check(sent.length > 8 && sent.every(valid) && c.toast === null, `cadence Custom: every one of the ${sent.length} values sent while typing is a string the backend takes (${sent.filter((x) => !valid(x)).map((x) => JSON.stringify(x)).join() || "no bad one"}; ${c.toast ?? "no error shown"})`);
	await click("#cad-custom");
	await press("Tab");
	c = await cadence();
	check(!c.open && c.focus === "native", `cadence Custom: Tab leaves the field, closes it and lands on Resolution (${c.focus})`);
	await click("#cad-custom");
	const lite = await evaluate(`(() => { const r = document.querySelector('#cad-seg [data-value="lite"]').getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()`);
	for (const type of ["mousePressed", "mouseReleased"]) await send("Input.dispatchMouseEvent", { type, x: lite[0], y: lite[1], button: "left", clickCount: 1 });
	await settle();
	c = await cadence();
	check(!c.open && c.pressed.join() === "Lite", `cadence: one click on Lite with the field open closes it and picks Lite (${c.pressed})`);
	await click("#cad-custom");
	c = await cadence();
	check(c.field === "0.2" && c.value === "0.2s", `cadence Custom: coming back to it keeps the last number (${c.field})`);

	const answers = await mock(`Promise.all([1.5, "0.1", "10.1", "fast", "", null, "lite", "1.50"].map((v) => m.invoke("get_setup").then((s) => m.invoke("set_settings", { settings: { ...s.settings, screenshot_cadence: v } })).then(() => "saved", (e) => /expected a string|unknown cadence/.test(e) ? "refused" : String(e))))`);
	check(answers.join() === "refused,refused,refused,refused,refused,refused,saved,saved", `the mock refuses a number, a value outside 0.2 to 10 and an unknown name, as the backend does (${answers})`);
	const dropped = await mock(`m.invoke("get_setup").then(({ settings: { screenshot_cadence, ...rest } }) => m.invoke("set_settings", { settings: rest })).then(() => m.invoke("get_setup")).then((s) => s.settings.screenshot_cadence)`);
	check(dropped === "balanced", `the mock saves settings without a cadence as Balanced, as the backend does (${dropped})`);
	const partial = await mock(`(async () => {
		const { settings } = await m.invoke("get_setup"), out = [];
		for (const name of ["mode", "system_audio", "live", "overlay_layout", "resolution", "source"]) {
			await m.invoke("set_settings", { settings: { ...settings, resolution: "720p", source: { kind: "display", id: "2" } } });
			const { [name]: _, ...rest } = (await m.invoke("get_setup")).settings;
			out.push(await m.invoke("set_settings", { settings: rest }).then(() => m.invoke("get_setup")).then((s) => JSON.stringify(s.settings[name]), (e) => e.split(": ").pop()));
		}
		return out.join(" | ");
	})()`);
	check(partial === 'missing field `mode` | missing field `system_audio` | missing field `live` | missing field `overlay_layout` | "1080p" | {"kind":"display"}', `the mock replaces all settings at once, as the backend does: it refuses a write without a mode or a switch and resets a size or source left out (${partial})`);

	await open("index.html?phase=idle", SETUP);
	await click('#cad-seg [data-value="heavy"]');
	for (const sel of ['[data-mode="meeting"]', '[data-setting="overlay_layout"][data-value="caption"]', '[data-setting="system_audio"]', '[data-setting="live"]', '[data-mode="walkthrough"]', '[data-setting="resolution"][data-value="720p"]', '[data-pick-display="2"]', "#win-card", '[data-pick-window="4201"]']) {
		await click(sel);
		await settle();
	}
	const writes = await saved();
	await click("#cad-custom");
	const FIELDS = "live,mode,overlay_layout,resolution,screenshot_cadence,source,system_audio";
	const short = (await saved()).filter((w) => Object.keys(w).sort().join() !== FIELDS || Object.values(w).some((x) => x == null));
	check(short.length === 0 && (await saved()).length === 10, `settings: every write, from each control that saves, carries every field the backend replaces (${short.map((w) => JSON.stringify(w)).join() || "none short"})`);
	check(writes.length === 9 && writes.every((w) => w.screenshot_cadence === "heavy"), `cadence Heavy: it goes along with all ${writes.length} settings writes, from the mode to the picked window (${writes.map((w) => w.screenshot_cadence)})`);

	// Start and the summary stay whole in view in every state, and the hint line shows only where it fits.
	const bottom = () => evaluate(`["start", "summary"].map((k) => document.querySelector("." + k).getBoundingClientRect()).every((r) => r.width > 0 && r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth) && document.querySelector(".start").getBoundingClientRect().top >= document.getElementById("res-opt").getBoundingClientRect().bottom + 8`);
	for (const [w, h] of [[1280, 800], [960, 640]]) for (const mode of ["walkthrough", "meeting"]) {
		await viewport(w, h);
		await open(`index.html?phase=idle&mode=${mode}`, SETUP);
		const bad = [], hints = [];
		for (const sel of ['[data-value="lite"]', '[data-value="balanced"]', '[data-value="heavy"]', "#cad-custom"]) {
			await click(`#cad-seg ${sel}`);
			l = await layout();
			hints.push((await cadence()).about);
			if (!(await bottom()) || fits(l).length) bad.push(`${sel}: ${fits(l).join("; ") || "Start or the summary is cut off"}`);
		}
		check(bad.length === 0, `cadence at ${w}×${h}, ${mode}: with each choice, Start and the summary show whole and the rail does not scroll${bad.map((b) => ` [${b}]`).join("")}`);
		const want = w === 1280 ? [...CHOICES.map((x) => x[3]), "A 1.5s probe. Choose 0.2 to 10 seconds."] : mode === "walkthrough" ? [...CHOICES.map((x) => x[3].replace(/^.*? probe\. /, "")), "Choose 0.2 to 10 seconds."] : [null, null, null, null];
		check(JSON.stringify(hints) === JSON.stringify(want), `cadence at ${w}×${h}, ${mode}: the hint line is ${w === 1280 ? "whole" : mode === "walkthrough" ? "short" : "left out"} (${hints.join(" | ")})`);
		await shot(`cadence-${mode}-${w}x${h}.png`);
	}
	check(await evaluate(`document.querySelector('#cad-seg [data-value="heavy"]').title`) === CHOICES[2][3], "cadence: where the hint is left out, hovering a choice still shows it");
	const tight = [];
	for (const w of [960, 1280]) for (const h of [640, 680, 720, 721, 760, 799, 800, 900]) {
		await viewport(w, h);
		await open(`index.html?phase=idle&mode=meeting&src=long&sel=w7001`, SETUP);
		l = await layout();
		if (l.scrolls || l.outside.length || !(await bottom())) tight.push(`${w}×${h}`);
	}
	check(tight.length === 0, `rail: no window height from 640 to 900 pushes Start or the summary out of view, even with a very long window title (${tight.join(", ") || "none"})`);

	// A Heavy recording can have 40 key frames: the Frames tab keeps them in even rows with whole captions.
	for (const [w, h] of [[1280, 800], [960, 640]]) {
		await viewport(w, h);
		await open("index.html?phase=review&frames=40", `!!document.querySelector(".rv-title")`);
		await click('[data-tab="frames"]');
		const f = await evaluate(`(() => {
			const cards = [...document.querySelectorAll(".frame-card")], rect = (el) => el.getBoundingClientRect(), list = document.getElementById("rv-list");
			const cols = new Set(cards.map((x) => Math.round(rect(x).left))).size, ticks = [...document.querySelectorAll(".lane .fr")], track = rect(ticks[0].parentElement);
			return { n: cards.length, cols, rows: new Set(cards.map((x) => Math.round(rect(x.querySelector("img")).top))).size, whole: cards.every((x) => [...x.querySelectorAll(".fm span")].every((s) => s.scrollWidth <= s.clientWidth + 1 && rect(s).height < 20)),
				scrolls: list.scrollHeight > list.clientHeight && list.scrollWidth <= list.clientWidth, ticks: ticks.length, inside: ticks.every((t) => rect(t).left >= track.left - 4 && rect(t).right <= track.right + 4), title: cards[1].title };
		})()`);
		check(f.n === 40 && f.rows === Math.ceil(40 / f.cols) && f.whole && f.scrolls, `review at ${w}×${h}: 40 frames sit in ${f.rows} even rows of ${f.cols}, each with a one-line caption, and the list scrolls`);
		check(f.ticks === 40 && f.inside && f.title === "f02 · 0:00.75 · scene change", `review at ${w}×${h}: the timeline has a tick for all ${f.ticks} frames, and a frame's tooltip gives its exact time (${f.title})`);
		await shot(`review-40-frames-${w}x${h}.png`);
	}

	// 7. The capsule says in words when it fell back, and shows notices.
	await viewport(760, 64);
	const capsule = () => evaluate(`(() => {
		const a = document.querySelector("#cap .alert"), c = document.getElementById("cap").getBoundingClientRect();
		if (!a) return null;
		const r = a.getBoundingClientRect();
		return { text: a.innerText, whole: a.scrollWidth <= a.clientWidth, inside: r.top >= c.top && r.bottom <= c.bottom && r.left >= c.left && r.right <= c.right, img: !!document.querySelector("#cap img:not(.logo)") };
	})()`);
	const CAP = `!!document.querySelector("#controls > *")`;
	for (const [q, want, name] of [
		["phase=countdown&sel=gonedisp", `Display "Dell U2720Q" is no longer connected; recording ${MAIN} instead.`, "countdown"],
		["phase=recording&sel=gonedisp", `Display "Dell U2720Q" is no longer connected; recording ${MAIN} instead.`, "recording"],
		["phase=recording&mode=meeting&nocall&sel=gonewin", `Window "Zoom Meeting" is no longer open; recording ${MAIN} instead.`, "meeting"],
		[`phase=recording&notice=${encodeURIComponent("<img src=x onerror=window.pwned=1>Could not open draw: no overlay window")}`, "<img src=x onerror=window.pwned=1>Could not open draw: no overlay window", "notice"],
	]) {
		await open(`capsule.html?${q}`, CAP);
		const c = await capsule();
		check(c?.text === want && c.whole && c.inside && !c.img, `capsule ${name}: shows "${c?.text}" in full inside 760×64`);
		await shot(`fix7-capsule-${name}.png`);
	}
	await open("capsule.html?phase=recording", CAP);
	check((await capsule()) === null, "capsule: nothing extra shows when the source is found and there is no notice");

	// A recording that ended by itself is processed, and the panel says so until that has been read.
	await viewport(1280, 800);
	const cut = "<img src=x onerror=window.pwned=1>The screen capture ended by itself";
	await open(`index.html?phase=processing&notice=${encodeURIComponent(cut)}`, `!!document.querySelector("#modal.open")`);
	const told = await evaluate(`({ text: document.querySelector("#modal .body").innerText, img: !!document.querySelector("#modal img"), focus: document.activeElement.textContent })`);
	await press("Enter");
	check(told.text === cut && !told.img && told.focus === "OK" && await evaluate(`!document.querySelector("#modal.open")`), `processing: a recording cut short says why, and Enter closes that (${JSON.stringify(told)})`);

	// Closing the window while a bundle is being made keeps it open, and it says so in view, over a dialog too.
	for (const [w, h] of [[1280, 800], [960, 640]]) {
		await viewport(w, h);
		for (const [q, want] of [["phase=processing&closing", "making this recording"], ["phase=processing", ""], ["closing", "importing this video"]]) {
			await open(`index.html?${q}`, `!!document.querySelector("main .proc, main .setup")`);
			const said = await evaluate(`(() => {
				const el = document.getElementById("closing"), r = el.getBoundingClientRect();
				document.querySelector("#modal").classList.add("open");
				const top = el.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
				return { text: el.innerText.trim(), seen: r.width > 0 && r.left >= 0 && r.right <= innerWidth && r.top >= 56 && top };
			})()`);
			check(want ? said.text === `showtell is still ${want}. It closes by itself when that is done.` && said.seen : !said.text && !said.seen, `closing at ${w}×${h} with ${q}: ${said.text || "says nothing"}`);
		}
	}

	// 8. A long source name in the review header ends in an ellipsis inside the page.
	for (const [w, h] of [[1280, 800], [960, 640]]) {
		await viewport(w, h);
		await open("index.html?phase=review&longsrc", `!!document.querySelector(".meta .tag")`);
		const t = await evaluate(`(() => {
			const tag = [...document.querySelectorAll(".meta .tag")].find((el) => el.innerText.startsWith("Google Chrome")), m = document.querySelector("main");
			return { right: Math.round(tag.getBoundingClientRect().right), edge: Math.round(m.getBoundingClientRect().right), sideways: m.scrollWidth > m.clientWidth, title: tag.title };
		})()`);
		check(t.right <= t.edge && !t.sideways, `review at ${w}×${h}: the source tag ends at x=${t.right}, inside the page (${t.edge}), with no sideways scroll`);
		check(t.title.startsWith("Google Chrome — Pull request #4821") && t.title.endsWith("GitHub"), "review: hovering the tag shows the full source name");
		await shot(`fix8-review-${w}x${h}.png`);
	}
	await viewport(1280, 800);

	await open("index.html?phase=idle", SETUP);
	await click("#win-card");
	await click('[data-act="refresh-sources"]');
	await waitFor(`document.querySelector(".toast")?.textContent.includes("Sources refreshed")`, "refresh sources toast");
	check(true, "the refresh button reloads discovered sources and confirms with a toast");

	const surface = () => evaluate(`(() => {
		const c = document.getElementById("ink"), shot = document.getElementById("shot");
		return { w: c.width, h: c.height, live: document.documentElement.classList.contains("live"), shot: shot.complete && shot.naturalWidth > 0, cover: shot.getBoundingClientRect().width === innerWidth };
	})()`);
	await open("draw.html?w=1280&h=800&shot=assets/clouds-desktop.png", DRAW);
	let s = await surface();
	check(s.w === 1280 && s.h === 800, `draw with a frozen shot: the canvas is the video size, not the shot's (${s.w}×${s.h})`);
	check(s.shot && s.cover, "draw with a frozen shot: the shot fills the window as the backdrop");
	check(!s.live, "draw with a frozen shot: the transparent live style is off");
	await open("draw.html?w=1280&h=800", DRAW);
	s = await surface();
	check(s.live && !s.shot, "draw without a shot: the surface is the transparent live overlay");

	await send("Page.addScriptToEvaluateOnNewDocument", { source: `window.sent = []; const log = console.log; console.log = (...a) => { if (a[0] === "draw_commit" || a[0] === "mark") window.sent.push(a); log(...a); };` });
	await open("draw.html?w=1920&h=1200&shot=assets/clouds-desktop.png", DRAW);
	const mouse = (type, x, y) => send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mouseReleased" ? 0 : 1, clickCount: 1 });
	await mouse("mousePressed", 128, 80);
	await mouse("mouseMoved", 448, 320);
	await mouse("mouseReleased", 448, 320);
	await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: 640, y: 400 });
	await send("Input.dispatchKeyEvent", { type: "keyDown", key: "m", code: "KeyM", text: "m", windowsVirtualKeyCode: 77 });
	await waitFor(`window.sent.length >= 2`, "the box and the mark to be sent");
	const [[, box], [, at]] = await evaluate("window.sent");
	check(JSON.stringify(box.bbox) === "[192,120,480,360]", `a box dragged from 128,80 to 448,320 on a 1280×800 window lands at video pixels 192,120 size 480×360 in a 1920×1200 video (${box.bbox})`);
	check(JSON.stringify(at) === "[960,600]", `a mark at window point 640,400 lands at video pixel 960,600 (${at})`);
	const pin = await evaluate(`document.querySelector(".pin")?.style.left`);
	check(pin === "640px", `the mark's pin shows where the pointer was (${pin})`);

	// 9. Every window sets all its text in Geist, except the command for the agent, which is in Geist Mono.
	// Both the family the CSS asks for and the font the glyphs came from count, so a font file that does not load,
	// or a character Geist does not have, fails too.
	await send("DOM.enable");
	await send("CSS.enable");
	const typefaces = async () => {
		const found = await evaluate(`(() => {
			const shown = (el) => el.checkVisibility() && el.getClientRects().length > 0;
			const own = (el) => [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.data.trim()).join("") || el.value || el.placeholder || "";
			return [...document.querySelectorAll("body, body *")].filter((el) => !["SCRIPT", "STYLE"].includes(el.tagName) && own(el) && shown(el)).map((el, i) => {
				el.dataset.typeface = i;
				const style = getComputedStyle(el);
				return { i, text: own(el).slice(0, 40), command: !!el.closest(".terminal .task, .terminal .inner"), family: style.fontFamily.split(",")[0].replaceAll('"', ""), digits: style.fontVariantNumeric, heading: !!el.closest(".heading") };
			});
		})()`);
		const { root } = await send("DOM.getDocument", { depth: 0 });
		for (const t of found) {
			const { nodeId } = await send("DOM.querySelector", { nodeId: root.nodeId, selector: `[data-typeface="${t.i}"]` });
			t.drawn = (await send("CSS.getPlatformFontsForNode", { nodeId })).fonts.map((f) => f.familyName + (f.isCustomFont ? "" : " (system)"));
		}
		return found;
	};
	// The placeholder in the preview goes when the first still comes, so the texts are read after that.
	const STILL = `${SETUP} && !document.getElementById("live-img").hidden`;
	const SETUP_TYPE = "index.html?phase=idle", REVIEW = `!!document.querySelector("#rv-list").children.length`, CENTRED = `!!document.querySelector(".centred")`;
	for (const [name, path, ready, ...clicks] of [
		["setup", SETUP_TYPE, STILL],
		["setup in Meeting", `${SETUP_TYPE}&mode=meeting`, STILL],
		["setup with a closed window", `${SETUP_TYPE}&sel=gonewin`, STILL],
		["the window list", SETUP_TYPE, STILL, "#win-card", '[data-act="refresh-sources"]'],
		["the custom cadence", SETUP_TYPE, STILL, "#cad-custom"],
		["the library", SETUP_TYPE, STILL, '[data-act="toggle-library"]'],
		["the import form", SETUP_TYPE, STILL, '[data-act="toggle-library"]', '#library-drawer [data-act="import"]'],
		...["countdown", "recording", "paused", "processing"].map((p) => [p, `index.html?phase=${p}`, CENTRED]),
		["an error", "index.html?phase=error", CENTRED, "summary"],
		...["transcript", "annotations", "frames"].map((t) => [`review, ${t}`, "index.html?phase=review", REVIEW, `[data-tab="${t}"]`]),
		...["countdown", "recording", "paused"].map((p) => [`capsule, ${p}`, `capsule.html?phase=${p}&mode=meeting&nocall&notice=Check`, CAP]),
		["overlay", "overlay.html?mode=meeting", `!!document.querySelector(".ln")`],
		["overlay as a caption bar", "overlay.html?layout=caption", `!!document.querySelector(".ln2")`],
		["draw", "draw.html?demo&w=1920&h=1200&shot=assets/clouds-desktop.png", DRAW],
	]) {
		await open(path, ready);
		for (const sel of clicks) await click(sel);
		await settle();
		await evaluate("document.fonts.ready.then(() => true)");
		const text = await typefaces();
		const wrong = text.filter((t) => {
			const want = t.command ? "Geist Mono" : "Geist";
			return t.family !== want || !t.drawn.length || t.drawn.some((f) => f !== want);
		});
		check(text.length > 3 && wrong.length === 0, `type, ${name}: all ${text.length} texts are in Geist${wrong.map((t) => ` ["${t.text}" asks for ${t.family}, drawn in ${t.drawn.join(" + ") || "nothing"}]`).join("")}`);
		const loose = text.filter((t) => /\d/.test(t.text) && !t.heading && t.digits !== "tabular-nums");
		check(loose.length === 0, `type, ${name}: numbers outside headings have digits of one width${loose.map((t) => ` ["${t.text}"]`).join("")}`);
	}
	const kept = await evaluate(`Promise.all(["system.css", "panel.css", "capsule.html", "overlay.html", "draw.html"].map((f) => fetch(f).then((r) => r.text()))).then((all) => [...new Set(all.join().match(/fonts\\/[^)]+/g))].sort())`);
	check(kept.join() === "fonts/Geist-Variable.woff2,fonts/GeistMono-Variable.woff2", `type: the app loads only Geist and Geist Mono (${kept.join(", ")})`);
});
