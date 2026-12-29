// Line icons for the main window, drawn on a 24 px grid with a 1.75 px stroke in currentColor.
const PATHS = {
	pen: `<path d="M5 17.5 15.5 7l2.5 2.5L7.5 20H5z"/><path d="M13.5 9l2.5 2.5"/><path d="M13 20.5h7"/>`,
	users: `<circle cx="9" cy="8.5" r="3.5"/><path d="M2.5 20c.8-3.6 3.4-5.5 6.5-5.5s5.7 1.9 6.5 5.5"/><path d="M15.5 5.2a3.5 3.5 0 0 1 0 6.6"/><path d="M18 15c1.8.8 3 2.4 3.5 5"/>`,
	mic: `<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5.5 11a6.5 6.5 0 0 0 13 0"/><path d="M12 17.5V21"/>`,
	speaker: `<path d="M4 9.5h3.5L12 6v12l-4.5-3.5H4z"/><path d="M15.5 9.5a3.5 3.5 0 0 1 0 5"/><path d="M18 7a7 7 0 0 1 0 10"/>`,
	transcript: `<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M7 10h10"/><path d="M7 14h6"/>`,
	model: `<rect x="6" y="6" width="12" height="12" rx="2"/><path d="M9.5 3v3"/><path d="M14.5 3v3"/><path d="M9.5 18v3"/><path d="M14.5 18v3"/><path d="M3 9.5h3"/><path d="M3 14.5h3"/><path d="M18 9.5h3"/><path d="M18 14.5h3"/>`,
	shield: `<path d="M12 3.5 18.5 6v5c0 4.2-2.7 7.6-6.5 9.5-3.8-1.9-6.5-5.3-6.5-9.5V6z"/><path d="m9.2 12 2 2 3.8-3.8"/>`,
	library: `<path d="M5 4.5v15"/><path d="M8.5 4.5v15"/><path d="M12 4.5v15"/><path d="m15.2 5 4.3 14.2"/>`,
	expand: `<path d="M4.5 9V4.5H9"/><path d="M15 4.5h4.5V9"/><path d="M19.5 15v4.5H15"/><path d="M9 19.5H4.5V15"/>`,
	shrink: `<path d="M9 4.5V9H4.5"/><path d="M19.5 9H15V4.5"/><path d="M15 19.5V15h4.5"/><path d="M4.5 15H9v4.5"/>`,
	window: `<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><path d="M3.5 9h17"/>`,
	region: `<path d="M4.5 8V4.5H8"/><path d="M11 4.5h2"/><path d="M16 4.5h3.5V8"/><path d="M19.5 11v2"/><path d="M19.5 16v3.5H16"/><path d="M13 19.5h-2"/><path d="M8 19.5H4.5V16"/><path d="M4.5 13v-2"/>`,
	refresh: `<path d="M19.5 12a7.5 7.5 0 1 1-2.2-5.3"/><path d="M19.5 4.5v4.5H15"/>`,
	close: `<path d="m6.5 6.5 11 11"/><path d="m17.5 6.5-11 11"/>`,
	minimize: `<path d="M6.5 12h11"/>`,
	maximize: `<rect x="6.5" y="6.5" width="11" height="11" rx="1.5"/>`,
	import: `<path d="M12 4v11"/><path d="m7.5 10.5 4.5 4.5 4.5-4.5"/><path d="M4.5 19.5h15"/>`,
	folder: `<path d="M3.5 6.5a1.5 1.5 0 0 1 1.5-1.5h4l2 2.5h8a1.5 1.5 0 0 1 1.5 1.5v8.5a1.5 1.5 0 0 1-1.5 1.5H5a1.5 1.5 0 0 1-1.5-1.5z"/>`,
	check: `<path d="m5 12.5 4.5 4.5L19 7.5"/>`,
	display: `<rect x="3" y="4.5" width="18" height="12" rx="2"/><path d="M8.5 20h7"/><path d="M12 16.5V20"/>`,
	keyboard: `<rect x="2.5" y="6" width="19" height="12" rx="2"/><path d="M6 10h.01"/><path d="M10 10h.01"/><path d="M14 10h.01"/><path d="M18 10h.01"/><path d="M8 14h8"/>`,
	pointer: `<path d="M5.5 3.5v15l4-3.7 2.8 5.8 2.3-1.1-2.8-5.8 5.7-.4z"/>`,
	warn: `<path d="M12 4 21 19.5H3z"/><path d="M12 10v4.5"/><path d="M12 17v.5"/>`,
	chevron: `<path d="m7 9.5 5 5 5-5"/>`,
	timer: `<circle cx="12" cy="13.5" r="7"/><path d="M12 13.5V10"/><path d="M9.5 3.5h5"/><path d="M12 3.5v3"/><path d="m18 7.5 1.5-1.5"/>`,
};

/** An inline SVG icon. `name` is a key of PATHS. */
export function icon(name, cls = "") {
	return `<svg class="ic ${cls}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${PATHS[name]}</svg>`;
}
