// Serves a UI directory over HTTP and drives one headless Chrome page through the DevTools protocol.
// CHROME overrides the browser.
import { createServer } from "node:http";
import { readFile, writeFile, mkdtemp, rm } from "node:fs/promises";
import { existsSync } from "node:fs";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { join, extname, resolve, sep } from "node:path";

const MAC_CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".png": "image/png", ".woff2": "font/woff2", ".json": "application/json" };

function serve(root) {
	return createServer(async (req, res) => {
		const file = resolve(root, "." + decodeURIComponent(new URL(req.url, "http://x").pathname));
		if (!file.startsWith(root + sep)) return res.writeHead(403).end();
		try {
			const body = await readFile(file);
			res.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream" }).end(body);
		} catch {
			res.writeHead(404).end();
		}
	});
}

async function connect(profile) {
	const portFile = join(profile, "DevToolsActivePort");
	for (let i = 0; !existsSync(portFile); i++) {
		if (i > 600) throw new Error("Chrome did not open a debugging port");
		await new Promise((r) => setTimeout(r, 100));
	}
	const port = (await readFile(portFile, "utf8")).split("\n")[0];
	const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
	const ws = new WebSocket(targets.find((t) => t.type === "page").webSocketDebuggerUrl);
	await new Promise((ok, bad) => { ws.onopen = ok; ws.onerror = bad; });
	let id = 0;
	const pending = new Map();
	ws.onmessage = (m) => {
		const msg = JSON.parse(m.data);
		if (!pending.has(msg.id)) return;
		const { ok, bad } = pending.get(msg.id);
		pending.delete(msg.id);
		msg.error ? bad(new Error(msg.error.message)) : ok(msg.result);
	};
	const send = (method, params = {}) => new Promise((ok, bad) => { pending.set(++id, { ok, bad }); ws.send(JSON.stringify({ id, method, params })); });
	const evaluate = async (expression) => {
		const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
		if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
		return result.value;
	};
	const waitFor = async (expression, what) => {
		for (let i = 0; i < 100; i++) {
			if (await evaluate(expression)) return;
			await new Promise((r) => setTimeout(r, 100));
		}
		throw new Error(`timed out waiting for ${what}`);
	};
	const screenshot = async (path) => {
		const { data } = await send("Page.captureScreenshot", { format: "png" });
		await writeFile(path, Buffer.from(data, "base64"));
	};
	return { send, evaluate, waitFor, screenshot, close: () => ws.close() };
}

/** Runs `body` against a page served from `root`, prints PASS/FAIL per check, and exits 1 when any failed. */
export async function runChecks(root, body) {
	root = resolve(root);
	const server = serve(root);
	await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
	const base = `http://127.0.0.1:${server.address().port}`;

	const chromeBin = process.env.CHROME ?? (existsSync(MAC_CHROME) ? MAC_CHROME : "google-chrome");
	const profile = await mkdtemp(join(tmpdir(), "showtell-headless-"));
	const chrome = spawn(chromeBin, ["--headless=new", "--no-sandbox", "--disable-gpu", "--hide-scrollbars", "--no-first-run", `--user-data-dir=${profile}`, "--remote-debugging-port=0", "about:blank"], { stdio: "ignore" });
	chrome.on("error", (e) => { console.error(`cannot start ${chromeBin}: ${e.message}`); process.exit(2); });

	let failed = 0;
	const check = (ok, what) => {
		console.log(`${ok ? "PASS" : "FAIL"} ${what}`);
		if (!ok) failed++;
	};
	try {
		const page = await connect(profile);
		await body({ base, check, ...page });
		page.close();
	} catch (e) {
		check(false, e.message);
	} finally {
		const exited = chrome.exitCode !== null || chrome.signalCode !== null ? null : new Promise((r) => chrome.once("exit", r));
		chrome.kill();
		server.close();
		await exited;
		await rm(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
	}
	console.log(failed ? `${failed} check(s) failed` : "all checks passed");
	process.exit(failed ? 1 : 0);
}
