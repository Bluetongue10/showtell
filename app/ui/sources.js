// How a saved window is found among the open ones. The panel and its browser mock both use this, and it follows the
// backend's rule, `resolve_source` in crates/showtell-media/src/sources.rs.

/** A window's name as the backend writes it: "App — Title", or whichever of the two it has. */
export function windowLabel(w) {
	const app = (w.app || "").trim();
	const title = (w.title || "").trim();
	if (!app) return title || w.id;
	if (!title || title.toLowerCase() === app.toLowerCase()) return app;
	return `${app} — ${title}`;
}

/**
 * The open window a saved choice means, and the sentence that says how it was found. Ids are reused after an app or
 * the machine restarts, so the same id is the saved window only for the same app. When the id is gone, the app's one
 * window with the saved title is it. A changed title, or several windows with the title, are not guessed between.
 * `why(main)` takes the main display's name and gives the backend's sentence, or is null when the window kept its id.
 */
export function findWindow(windows, { id, app, title }) {
	const name = (x) => (x ?? "").trim().toLowerCase();
	const byId = id ? windows.find((w) => w.id === id) ?? windows.find((w) => Number(w.id) === Number(id)) : null;
	if (byId && (!name(app) || name(app) === name(byId.app))) return { window: byId, why: null };
	const label = windowLabel({ id, app, title });
	const saved = (title ?? "").trim();
	const titled = name(app) && saved ? windows.filter((w) => name(w.app) === name(app) && (w.title ?? "").trim() === saved) : [];
	if (titled.length === 1) return { window: titled[0], why: () => `Window "${label}" was closed and opened again; recording it.` };
	return {
		window: null,
		why: (main) => titled.length
			? `Window "${label}" is no longer open, and ${titled.length} ${titled[0].app.trim()} windows have its title; recording ${main} instead.`
			: `Window "${label}" is no longer open; recording ${main} instead.`,
	};
}
