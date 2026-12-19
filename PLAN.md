# Showtell: working notes

Date: 16 Dec 2026. Branch `plan/initial`. Research and planning only, no app code.

The goal is a desktop tool that records the screen while the user narrates and draws on it. It writes a bundle that Claude Code, Codex, and Cursor can read without a human in the loop. Those agents read images and text but not video. The bundle therefore turns one recording into a transcript, a list of drawings, and key frames, all on one timeline. The polished version of these notes is `reports/plan.html`.

## Headline findings

1. **The Hex the brief names is retired.** `kitlangton/Hex` (Swift, MIT) says "This Swift app is no longer maintained" and points to `anomalyco/hex`. It has no library product, CLI, URL scheme, or XPC. It throws away all timing and keeps only pasted text. Evidence: `Hex/README.md:3`, `TranscriptionClient.swift:272-277`, and `ParakeetClient.swift:128-130` in a clone at 3e30072.
2. **Its Rust successor already does most of this product.** `anomalyco/hex` is MIT, version 3.8.1, with its head commit on 2026-12-16. Its "Annotate" feature records the screen while you draw and talk on macOS, Windows, and Linux. It writes a `.hexannotation` folder holding `annotation.json`, `summary.md`, `frames/`, a contact sheet, `recording.mp4`, and `audio.wav`, with word-timed transcripts (`docs/hex-annotation.md`). It also ships an agent skill (`skills/hex-annotate/SKILL.md`). Upstream does not take pull requests (`README.md:167`).
3. **Hex Annotate still misses parts of the spec.**
   - It has no box or spotlight tool. Its shapes are recognized from freehand red ink (`crates/router/src/model.rs:489-499`).
   - The colour is fixed (`crates/capture/src/render.rs:10`).
   - A grep found no undo. There is no JSON Schema.
   - Its router delivers only to OpenCode (`crates/router/src/lib.rs:1`). Claude Code and Codex users paste from the clipboard or point the agent at `summary.md` (`site/src/annotate-page.ts:17-19`). Cursor works the same way. That handoff is the same as our planned MVP's, so handoff is not a gap today.
   - Recording needs the whole Hex app. That app is about 557k lines in `src/` and ships a release every few days. Annotate itself is about 36k lines in `crates/capture` plus about 22k in `src/capture_host*`.
   - Upstream takes no pull requests but invites issues and says "our agents usually turn it around fast" (`README.md:167-168`).
   - Nobody in this research ran Hex. Its three-OS support is read from docs and source.
4. **Other agent-oriented recorders exist.** Loom "Record for agent" is cloud-only, in open beta, limited to Business + AI and Enterprise plans, and capped at 5 minutes. It writes a markdown agent prompt with keyframes, a transcript quote, timestamps, and clicks, and its drawings appear in the keyframes. MarkuprPlus (MIT, macOS and Windows) draws on the live screen and writes `feedback-report.md`, `metadata.json`, and marked PNGs. watch-mcp, Clipy, Klipr, and Builder.io Clips hand off frames and transcripts through MCP. None of them covers Linux Wayland with boxes, spotlight, and a typed event log.
5. **Agents read frames and text, not video.**
   - Claude Code reads PNG, JPEG, GIF, and WebP and documents no video input.
   - Codex documents only PNG and JPEG input.
   - Cursor takes images, and its staff say video is "building and testing internally". SpaceX renamed it Grok Build, as reported by Dealroom on 2026-11-30.
   - Only Gemini takes video natively.
   - Claude's high-resolution tier (Claude 4.7 and later) caps an image at a 2576 px long edge and 4784 visual tokens. A 1920x1080 frame is not resized there and costs 2691 tokens. Above 20 images per request, a stricter per-image limit applies.

## Decisions

The trail, with evidence pointers, is in `.audit/plan.tsv` (local, not committed).

| Decision | Why |
|---|---|
| Run a 1-week M0 trial of Hex Annotate before building, with the criteria written down first | It covers most of the spec. The gaps (boxes, spotlight, colours, schema, standalone recording) need to be confirmed as real pain. Filing upstream issues for the missing tools is a third option next to build and fork |
| If M0 says build, the core is a Rust library plus CLI with per-OS backends | Capture is per-OS in every app studied (Hex, Cap, screenpipe, OBS). One core writes every bundle, so the format cannot drift between OSes |
| Overlays are native windows driven from Rust, not webviews | Handy needs NSPanel, gtk-layer-shell, and WebKitGTK workarounds, and still gets "half-transparent ghost" pixels. Electron documents `setAlwaysOnTop` as not supported on Wayland |
| Tauri 2 only for ordinary windows (tray, settings, onboarding, library) | These windows are opaque and ordinary. The core does not depend on the shell |
| Transcribe with transcribe.cpp and Parakeet TDT 0.6B v3 on every OS | This is the engine Rust Hex and Handy use. It is MIT and runs on Metal, Vulkan, CUDA, and CPU. Its C API returns word rows in int64 ms. One engine means one tokenizer and one word-assembly routine |
| Transcribe after recording stops, not live | Parakeet runs about 14x real time on CPU on a 2020 laptop (Handy catalog). Batch is simpler and makes word times final |
| One clock: integer ms from the first video frame | An agent can seek `video.mp4` with any `t`. The audio offset is internal |
| One pixel space: video pixels, which equal key-frame pixels | The default long edge is 1920 px. Claude's high-res tier does not resize that, so coordinates match the image the model sees. The standard tier resizes 1920x1080 to 1456x819, Claude Code's Read downscales large images, and nobody has checked Codex or Grok Build. The manifest records the frame size so an agent can rescale |
| Annotations are a tagged union by `kind` (`ink`, `box`, `arrow`, `spotlight`) | The user picks a tool, so the record names the tool. Hex has to guess shapes from freehand ink |
| `video.ink` says whether the overlay is in the video | macOS and Windows can exclude the overlay from capture. The Linux ScreenCast portal has no exclusion option, so we expect monitor casts to include layer-shell and XWayland overlays. Nobody has tested that yet, and the M0 spike checks it. One field replaces per-OS reader logic |
| Handoff in the MVP is a folder plus a "copy prompt" | Every agent reads files by path. MCP and skill installers come later and read the same folder |

## Architecture

```
                 +-----------------------------+
                 |  Shell (Tauri 2)            |  tray, settings, onboarding, library
                 +--------------+--------------+
                                | commands and events
+---------------------------------------------------------------------+
| core (Rust library, also exposed as the `showtell` CLI)             |
|  clock      host time -> bundle ms; one anchor per recording        |
|  bundle     typed model, JSON Schema generated from it, validator,  |
|             atomic writer (manifest.json written last)              |
|  ink        geometry and styles, one rasterizer (tiny-skia) for     |
|             key frames and the contact sheet                        |
|  transcribe engine trait; transcribe.cpp impl; words -> segments    |
|  frames     key-frame selection, extraction, contact sheet          |
|  readme     README.md renderer from the typed model                 |
+------------+-------------------+-------------------+----------------+
| capture    | macOS: ScreenCaptureKit + AVAssetWriter (H.264), mic   |
| (per OS)   | Windows: Windows.Graphics.Capture + Media Foundation   |
|            | Linux: ScreenCast portal + PipeWire (+VA-API / x264);  |
|            |        X11: XShm + XFixes                              |
+------------+--------------------------------------------------------+
| overlay    | macOS: NSPanel per display, level >= 101, all Spaces   |
| (per OS)   | Windows: layered topmost NOACTIVATE window             |
|            | Linux: wlr-layer-shell (KDE, wlroots, Hyprland, niri,  |
|            |        COSMIC); X11 override-redirect + XShape;        |
|            |        GNOME: freeze-and-mark, opt-in XWayland ink     |
+------------+--------------------------------------------------------+
| hotkeys    | macOS: RegisterEventHotKey (likely no Input Monitoring;|
|            |        inferred, not documented)                       |
| (per OS)   | Windows: RegisterHotKey; Linux: GlobalShortcuts portal |
|            | (GNOME 48+, KDE), XGrabKey, or a desktop keybinding    |
|            | that runs `showtell toggle`                            |
+------------+--------------------------------------------------------+
```

Each backend emits values on the host clock: mach time on macOS, QPC on Windows, and CLOCK_MONOTONIC on Linux. The clock module converts at the boundary, and nothing downstream sees host time. Branded types `Ms` and `VideoPx` keep times and coordinates from mixing with raw numbers. Overlay input arrives in logical points and is converted to video pixels in the backend, once.

Use these crates, which were current on 2026-12-16 per crates.io:
- `screencapturekit` 12.0.2.
- `windows-capture` 2.0.1.
- `ashpd` 0.14.3 and `pipewire` 0.10.1.
- `cpal` 0.18.2.
- `transcribe-cpp` 0.6.0, pinned.

Avoid `scap` (abandoned; Cap replaced it in-tree) and `crabgrab` (archived).

## Bundle format v1

```
2026-12-16_1403_login-button.showtell/
  manifest.json        typed record; written last by atomic rename, so its presence means complete
  README.md            what to open first, then a timeline of said / drew / frame
  transcript.json      canonical transcript, same schema on every OS
  frames/f01.png       key frame with marks drawn by the core renderer
  frames/f01.clean.png same moment without marks (only when video.ink = "excluded")
  contact-sheet.png    every key frame in a grid, captioned with its time
  video.mp4            H.264 + AAC narration
  audio.wav            16 kHz mono, exactly what the transcriber read
```

Rules:
- Times are integer ms from the first video frame.
- Coordinates are integer pixels in the video frame, origin top left. `bbox` is `[x, y, w, h]`.
- Ink points are `[x, y, dt_ms]`, with `dt_ms` relative to the annotation's `t_start`.
- `t_cleared: null` means the mark stayed until the end.
- `frames[].words` is an inclusive index range into `transcript.json` `words`.
- Unknown fields must be preserved by readers (additive changes stay v1).
- The JSON Schema is generated from the Rust types, and `showtell validate` checks a bundle against it.
- At most 20 key frames by default, to stay inside claude.ai's 20 per turn and the API's stricter limit above 20 images.

Example `manifest.json`:

```json
{
  "schema": "showtell.bundle/v1",
  "id": "01JFB6Q7Z8K3M2N4P5R6S7T8V9",
  "title": "Login button misaligned on narrow windows",
  "created_at": "2026-12-16T14:03:22Z",
  "duration_ms": 94200,
  "recorder": { "version": "0.1.0", "os": "macOS 15.6", "capture": "screencapturekit" },
  "video": { "file": "video.mp4", "width": 1920, "height": 1200, "fps": 30, "ink": "excluded" },
  "source": { "kind": "display", "name": "Built-in Retina Display", "width_px": 3024, "height_px": 1890 },
  "audio": { "file": "audio.wav", "sample_rate": 16000, "channels": 1 },
  "transcript": { "file": "transcript.json", "language": "en", "granularity": "word" },
  "annotations": [
    { "id": "a1", "kind": "box", "t_start": 12480, "t_end": 13120, "t_cleared": 21000,
      "color": "#FF3B30", "bbox": [1312, 88, 420, 64] },
    { "id": "a2", "kind": "arrow", "t_start": 15010, "t_end": 15400, "t_cleared": 21000,
      "color": "#FF3B30", "from": [980, 420], "to": [1300, 130], "bbox": [980, 130, 320, 290] },
    { "id": "a3", "kind": "spotlight", "t_start": 40200, "t_end": 40900, "t_cleared": 52800,
      "shape": "ellipse", "bbox": [210, 640, 600, 260] },
    { "id": "a4", "kind": "ink", "t_start": 61000, "t_end": 62350, "t_cleared": null,
      "color": "#FFCC00", "style": "highlighter", "width": 12,
      "points": [[402, 905, 0], [455, 907, 120], [610, 910, 1350]], "bbox": [402, 899, 208, 17] }
  ],
  "frames": [
    { "id": "f01", "t": 13200, "reason": "annotation", "annotations": ["a1"],
      "file": "frames/f01.png", "clean_file": "frames/f01.clean.png", "words": [28, 37] },
    { "id": "f02", "t": 15500, "reason": "annotation", "annotations": ["a1", "a2"],
      "file": "frames/f02.png", "clean_file": "frames/f02.clean.png", "words": [38, 49] },
    { "id": "f03", "t": 40950, "reason": "annotation", "annotations": ["a3"],
      "file": "frames/f03.png", "clean_file": "frames/f03.clean.png", "words": [102, 118] }
  ],
  "contact_sheet": "contact-sheet.png",
  "readme": "README.md"
}
```

Example `transcript.json` (abridged):

```json
{
  "schema": "showtell.transcript/v1",
  "engine": { "name": "transcribe.cpp", "version": "0.6.0", "backend": "metal" },
  "model": { "id": "parakeet-tdt-0.6b-v3", "quant": "Q8_0", "sha256": "<pinned>", "license": "CC-BY-4.0" },
  "language": "en",
  "granularity": "word",
  "text": "So here the login button is pushed off the edge. ...",
  "segments": [
    { "start_ms": 11800, "end_ms": 16050, "text": "So here the login button is pushed off the edge.", "words": [28, 37] }
  ],
  "words": [
    { "start_ms": 11800, "end_ms": 11960, "text": "So", "confidence": 0.94 }
  ]
}
```

`confidence` is the mean token probability from transcribe.cpp. Its header calls this "a confidence hint, not a calibrated probability", so the schema says the same. If a user picks Whisper for a language Parakeet v3 lacks, `granularity` may be `"segment"` and `words` may be empty. Readers branch on that field, not on the OS.

Example `README.md`:

```markdown
# Login button misaligned on narrow windows
Recorded 2026-12-16 14:03 UTC, 1:34, macOS 15.6, 1920x1200.

Open contact-sheet.png first, then the frames below. Coordinates are pixels in the
1920x1200 frame images, origin top left. Times are m:ss into video.mp4.

| Time | Said | Drew | Frame |
|---|---|---|---|
| 0:12 | "So here the login button is pushed off the edge." | box a1 at (1312, 88), 420x64 | frames/f01.png |
| 0:15 | "It should sit next to the search field." | arrow a2 from (980, 420) to (1300, 130) | frames/f02.png |
| 0:40 | "This error only shows up after a resize." | spotlight a3 around (210, 640), 600x260 | frames/f03.png |

Full transcript: transcript.json. Machine-readable record: manifest.json.
```

## Key frames

Pick a frame for each of these reasons:
- `annotation`, when each mark is finished in the video (SPEC.md sets the time). Marks on the same screen within a few seconds share one frame.
- `speech_cue`, for words such as "here", "this", or "look" when the picture changed.
- `scene_change`, for a large pixel diff.
- `start` and `end`.

Cap the total at 20. Frames are PNG at the video resolution. Codex documents only PNG and JPEG, and Claude's docs warn that heavy JPEG compression hurts text. Hex's cue-word and grouping rules (`crates/capture/src/keyframes.rs`) are a good reference.

## Overlay and tools

The MVP has four tools: ink (pen or highlighter), box, arrow, and spotlight (rectangle or ellipse, dims the rest). It has three preset colours, undo last, and clear all. Hotkeys toggle draw mode. Esc leaves draw mode where the OS lets us grab it; GNOME cannot.

The overlay passes clicks through by default and takes the pointer only in draw mode. The floating recording capsule is drawn in the same overlay layer.

Spotlight on macOS is one full-screen dim layer with an even-odd hole. Elsewhere the same geometry is rasterized.

## Platform support matrix

| Environment | Capture | Live ink | Hotkeys | Tier |
|---|---|---|---|---|
| macOS 15+ (Apple silicon first) | ScreenCaptureKit, overlay excluded by window ID | NSPanel per display | RegisterEventHotKey | 1 |
| Windows 11 | WGC, overlay excluded with WDA_EXCLUDEFROMCAPTURE | layered topmost window | RegisterHotKey | 1 |
| Windows 10 22H2 | WGC; yellow border always shown | same | same | 2, and the OS is out of support since 2025-10-14 |
| Linux X11 | XShm + XFixes | override-redirect ARGB + XShape | XGrabKey | 1 |
| KDE Wayland | portal + PipeWire, persist_mode 2 | layer-shell | GlobalShortcuts portal | 1 |
| Sway, Hyprland, niri, COSMIC | portal (wlr persists only with XDPW_PERSIST_MODE) | layer-shell | Sway: bind a CLI command. Hyprland: portal | 2 |
| GNOME Wayland 48+ | portal + PipeWire | no layer-shell in Mutter. Default freeze-and-mark; opt-in XWayland ink | GlobalShortcuts portal | 3 |
| GNOME Wayland 46 and older | same | same | gsettings custom keybinding runs the CLI (toggle only) | 3 |

**Freeze-and-mark.** This is a proposal for GNOME, not prior art. A hotkey grabs the latest PipeWire frame and shows it full screen in a normal window. The user draws on it, and Esc or the capsule closes it. Recording keeps running, so the video shows the frozen frame with ink. Annotation events carry real times.

The first spike decides whether a GNOME Shell extension can give live ink instead. Nobody has verified that yet.

## Transcription across OSes

- macOS uses transcribe.cpp on Metal. Windows and Linux use transcribe.cpp on Vulkan with a CPU fallback. Every OS uses the same GGUF model, pinned by Hugging Face revision and SHA-256, downloaded on first run.
- The default model is Parakeet TDT 0.6B v3 (CC-BY-4.0, 25 European languages). It scores 4.83% FLEURS English WER and runs 13.7x real time on CPU on a Ryzen 4750U (Handy catalog).
- Parakeet Unified English scores better (3.99%) but uses the NVIDIA Open Model License. Review that license before making it the default.
- v3 quality varies a lot by language. In Handy's catalog, FLEURS WER is 3.65% for Spanish and 5.30% for French, but 18.64% for Danish and 35.33% for Greek (`src-tauri/src/catalog/catalog.json`).
- transcribe.cpp's Parakeet docs warn that v3 "can drift into English on accented spontaneous speech", and French WER on full talks rises from 12.4% to 17.7%.
- Narration in English is the safe default. Other languages need a test on real narration.
- Whisper large-v3-turbo is opt-in for other languages.
- Rust Hex can be an optional backend later through its local `/transcriptions` API with timestamps. That API sits behind a Labs flag and is version 6 of its wire format, so it cannot be the default.
- Parity is checked by golden tests. Fixed WAVs go through every OS and backend, then words and times are diffed with a tolerance set in advance. The schema is identical by construction. Text and times may differ slightly between GPU backends, and nobody has measured by how much.

## MVP (macOS only)

The MVP includes:
- One display, picked with the system picker.
- Mic narration.
- The four tools, colours, undo, and clear.
- Hotkeys and a menu-bar item.
- Transcription after recording.
- The full bundle: manifest, README, transcript, frames and clean frames, contact sheet, video, and audio.
- "Copy prompt" and "Reveal in Finder".
- `showtell validate`.
- A signed, notarized DMG.

Compared with Hex Annotate today, the MVP gives up:
- Windows and Linux.
- Window capture.
- Auto-crop to the active window.
- Click and app-change events.
- An agent skill.

These wait until later:
- Windows and Linux (M5, M6).
- A detail crop around each mark, grabbed at source resolution. Frames at 1920 px shrink a 3024 px Retina display, and small code text may become hard to read.
- Window and region capture, and multi-display recording.
- System audio.
- Click and keystroke events, which need Input Monitoring on macOS.
- Live captions.
- An inked-video export.
- A video proxy of 20 MB or less for Gemini.
- An MCP server with a `latest` resource.
- A skill and rule installer for Claude Code, Codex, and Cursor.
- Trim and redaction.
- A `.hexannotation` exporter.
- A Rust Hex transcription backend.

## Milestones

The estimates are guesses for one engineer who knows Rust, about 16 weeks in total.

| # | Milestone | Exit check |
|---|---|---|
| M0 | Premise check, 1 wk. Write the criteria first: which missing tools block real work, and whether the agents answer correctly from Annotate bundles. Use Hex Annotate on 3 real bugs with Claude Code, Codex, and Cursor. File upstream issues for the missing tools. Start the GNOME overlay spike, and check whether portal casts include the overlay | A written build, fork, wait-for-upstream, or adopt decision, scored against the criteria |
| M1 | Format and core, 2 wk. Rust types, generated schema, validator, README renderer, frame selection, contact sheet, built against hand-made fixture bundles. Agent eval: 3 fixtures with 5 questions each | Validator passes the fixtures, and each agent answers at least 13 of 15 correctly |
| M2 | Transcription, 1 wk. transcribe-cpp + Parakeet v3, model download with hash check, transcript.json | Golden-WAV test green on macOS. Real-time factor measured and explained |
| M3 | macOS capture and overlay, 3 wk. SCK + AVAssetWriter + mic on one clock, overlay per display, tools, hotkeys, exclusion | Sync test after 10 minutes. An on-screen ms clock and a drawn box agree within one frame (33 ms). A spoken "now" agrees within 100 ms, because word times resolve to about 80 ms (inferred from the encoder frame rate) |
| M4 | macOS MVP, 2 wk. Onboarding for permissions, capsule, copy prompt, signing and notarization | 10 real recordings used with agents, with the issues logged |
| M5 | Linux, 4 wk. X11, KDE, and wlroots live ink. GNOME per the spike. Portal restore tokens. Vulkan/CPU transcription | M1 to M3 checks pass on Ubuntu GNOME, Fedora KDE, Sway, and X11. Transcript parity within tolerance |
| M6 | Windows, 3 wk. WGC + Media Foundation + WDA exclusion + layered overlay + RegisterHotKey | Same checks on Windows 11 |

Linux comes before Windows because Linux is a firm requirement and has the most unknowns. Windows capture and overlays are well documented. The order can swap if Windows users matter more.

## Risks

- **GNOME Wayland live ink.** Mutter has no layer-shell. Hex does it only through XWayland behind a Labs flag, and Esc does not work there. Mitigation: the spike in M0, freeze-and-mark as the default, and a Shell extension if the spike shows it works.
- **Redundancy.** Hex Annotate and Loom "Record for agent" may already be good enough. Mitigation: M0.
- **transcribe.cpp churn.** It is version 0.6.0, about six months old, with 30 releases, and Hex carries 5 patches on a fork. Mitigation: pin the version, wrap it behind our own engine trait, and keep whisper.cpp or sherpa-onnx as fallbacks.
- **Cross-backend numeric drift.** The same model on Metal, Vulkan, and CPU may produce slightly different words or times. Mitigation: tolerance-based golden tests, and record the backend in transcript.json.
- **macOS TCC friction.** Screen Recording consent comes back monthly, and grants tie to the signing identity. The picker avoids the "bypass the private window picker" alert. Whether it also avoids the monthly prompt is unconfirmed. Mitigation: use the picker, a stable Developer ID from day one, and onboarding that explains both.
- **Frame legibility.** 1920 px frames shrink Retina captures, and the standard Claude tier and other agents shrink them further. Mitigation: per-mark detail crops (later list), and the agent eval in M1 includes small-text questions.
- **Hex dependence.** Even if we build, our transcription engine and much of the design follow Hex and Handy, which both change weekly. Mitigation: pin versions and keep our own schema.
- **SCK quirks.** Apple does not document which clock frame timestamps use. A forum report says `captureMicrophone` plus `SCRecordingOutput` corrupts the MP4. `NSWindow.sharingType = .none` does not hide windows from SCK on macOS 15.4 and later. Mitigation: AVAssetWriter, filter exclusion by window ID, and a measured clock test in M3.
- **Windows yellow border.** Turning it off needs `graphicsCaptureWithoutBorder` consent, which may need a packaged app. Mitigation: accept the border in v1.
- **Linux encode stack.** PipeWire DMA-BUF, VA-API, and NVIDIA quirks. Hex spends about 3,600 lines on this. Mitigation: an x264 CPU fallback, and budget M5 at 4 weeks.
- **Agent limits keep moving.** Claude's high-res tier arrived and Cursor became Grok Build in 2026.
- **Nothing was run.** Every Hex, Handy, and transcribe.cpp claim comes from reading docs and source. M0 and M2 are the first runs. Mitigation: frame count and size are settings, and the manifest records them.
- **Privacy.** Recordings capture secrets. Mitigation: bundles stay local, "copy prompt" shares only paths, and redaction is planned.
- **Model licences.** CC-BY-4.0 needs attribution in the app and in transcript.json. The NVIDIA Open Model License needs review.

## Open questions for the user

Each question has a default the plan already assumes.

1. Is Hex itself required (for example, you already run it and want its vocabulary), or is "Hex's engine and models" enough? Default: embed the same engine and models, with Hex as an optional backend later.
2. Will you run the M0 week with Hex Annotate before we build? Default: yes.
3. Ink in the video. Default: clean video plus inked frames on macOS and Windows, inked video on Linux. Alternative: always burn ink in.
4. Which agents matter most, and do you want an MCP server in the MVP? Default: folder plus copy prompt, MCP later.
5. Languages. Default: English first, on Parakeet v3. v3 covers 25 European languages, but quality varies a lot by language (Greek WER is 35%). Is English-only fine, or are other languages needed?
6. Distribution and licence. Default: direct download, open source under MIT.
7. Platform floor. Default: macOS 15+, Apple silicon first. Intel Macs would get CPU-only transcription.
8. Product name. "showtell" is a placeholder used in schema ids.
9. Linux desktop priority. Default: Ubuntu GNOME first, then KDE, then wlroots.
10. Recording length. Default: a 15-minute soft cap.

## Research sources

The links are in `reports/plan.html`. Local clones read during research are under `/tmp/research-*`: `anomalyco/hex` at 2bf034f, `kitlangton/Hex` at 3e30072, FluidAudio, WhisperKit, Handy, transcribe.cpp, Cap, Gromit-MPX, Rune, KeyCastr, and the portal backends.
