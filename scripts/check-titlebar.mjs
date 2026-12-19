#!/usr/bin/env node
// Window controls follow the host OS: left in macOS order on macOS, right everywhere else.
// Renders the panel in headless Chrome under each OS's user agent and checks the header layout.
//   node scripts/check-titlebar.mjs [ui-dir]   (default app/ui; CHROME overrides the browser)
import { join } from "node:path";
import { runChecks } from "./headless.mjs";

const UA = {
	macos: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)",
	linux: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)",
	windows: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0",
};

await runChecks(process.argv[2] ?? join(import.meta.dirname, "../app/ui"), async ({ base, check, send, evaluate, waitFor }) => {
	const rect = (sel) => `(() => { const r = document.querySelector(${JSON.stringify(sel)})?.getBoundingClientRect(); return r && { left: r.left, right: r.right }; })()`;
	const viewport = (width, height) => send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });

	async function load(os) {
		await send("Emulation.setUserAgentOverride", { userAgent: UA[os] });
		await send("Page.navigate", { url: `${base}/index.html?phase=idle` });
		await waitFor(`document.readyState === "complete" && document.querySelector(".app > .appbar #engine")?.textContent.length > 0`, `the ${os} header`);
		await evaluate("document.fonts.ready.then(() => true)");
		return evaluate(`(() => {
			const bar = document.querySelector(".app > .appbar");
			const box = (el) => { const r = el.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom }; };
			const items = [...bar.children].filter((el) => !el.classList.contains("grow") && el.getBoundingClientRect().width > 0).map((el) => ({ name: el.id || el.className || el.textContent, ...box(el) }));
			const win = (w) => box(bar.querySelector('[data-win="' + w + '"]'));
			return { bar: box(bar), items, logo: box(bar.querySelector(".logo")), engine: box(bar.querySelector("#engine")), library: box(bar.querySelector(".libbtn")), ctl: box(bar.querySelector(".winctl")), close: win("close"), minimize: win("minimize"), maximize: win("maximize") };
		})()`);
	}

	async function dialog() {
		await evaluate(`document.querySelector('[data-act="toggle-library"]').click(), true`);
		await evaluate(`document.querySelector('#library-drawer [data-act="import"]').click(), true`);
		await waitFor(`!!document.querySelector("#modal .titlebar .ctl")`, "the import dialog");
		return {
			ctl: await evaluate(rect("#modal .titlebar .ctl")),
			title: await evaluate(rect("#modal .titlebar > span:first-child")),
		};
	}

	const overlaps = (items) => items.flatMap((a, i) => items.slice(i + 1).filter((b) => a.left < b.right && b.left < a.right).map((b) => `${a.name} / ${b.name}`));
	const leftmost = (t) => t.items.reduce((a, b) => (b.left < a.left ? b : a));
	const rightmost = (t) => t.items.reduce((a, b) => (b.right > a.right ? b : a));
	const centred = (t) => t.items.every((i) => Math.abs((i.top + i.bottom) / 2 - (t.bar.top + t.bar.bottom - 1) / 2) <= 1);

	await viewport(1280, 800);
	const linux = await load("linux");
	for (const [os, t] of [["linux", linux], ["windows", await load("windows")]]) {
		check(leftmost(t).left === t.logo.left, `${os}: the logo is the leftmost header item`);
		check(t.minimize.right <= t.maximize.left && t.maximize.right <= t.close.left, `${os}: controls read minimize, maximize, close from left to right`);
		check(rightmost(t).right === t.ctl.right, `${os}: the window controls are the rightmost header item`);
		check(t.engine.right <= t.library.left && t.library.right <= t.ctl.left, `${os}: "On device", then Library, sit just before the window controls`);
		check(overlaps(t.items).length === 0, `${os}: no header items overlap${overlaps(t.items).map((o) => " " + o)}`);
		const d = await dialog();
		check(d.ctl.left >= d.title.right, `${os}: the dialog close box sits right of its title`);
	}
	check(centred(linux), "linux: every header item is centred on the header's height");

	const mac = await load("macos");
	check(mac.close.right <= mac.minimize.left && mac.minimize.right <= mac.maximize.left, "macos: controls read close, minimize, maximize from left to right");
	check(mac.ctl.right <= mac.logo.left, "macos: the window controls sit left of the logo");
	check(leftmost(mac).left === mac.ctl.left, "macos: the window controls are the leftmost header item");
	check(mac.ctl.left - mac.bar.left === linux.logo.left - linux.bar.left, `macos: the controls are inset from the left edge as far as the Linux logo is (${mac.ctl.left - mac.bar.left}px vs ${linux.logo.left - linux.bar.left}px)`);
	check(mac.logo.left - mac.ctl.right === linux.ctl.left - linux.library.right, `macos: the controls-to-logo gap matches the Linux Library-to-controls gap (${mac.logo.left - mac.ctl.right}px vs ${linux.ctl.left - linux.library.right}px)`);
	check(rightmost(mac).right === mac.library.right, "macos: the Library button is the rightmost header item");
	check(mac.bar.right - mac.library.right === linux.logo.left - linux.bar.left, `macos: the Library button is inset from the right edge as far as the Linux logo is from the left (${mac.bar.right - mac.library.right}px vs ${linux.logo.left - linux.bar.left}px)`);
	check(overlaps(mac.items).length === 0, `macos: no header items overlap${overlaps(mac.items).map((o) => " " + o)}`);
	const d = await dialog();
	check(d.ctl.right <= d.title.left, "macos: the dialog close box sits left of its title");

	await viewport(960, 640);
	for (const os of ["linux", "macos"]) {
		const t = await load(os);
		check(overlaps(t.items).length === 0 && t.items.every((i) => i.left >= t.bar.left && i.right <= t.bar.right), `${os} at 960×640: the header items fit without overlapping${overlaps(t.items).map((o) => " " + o)}`);
	}
});
