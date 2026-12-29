# showtell product spec and control panel

16 Dec 2026, updated 17 Dec 2026 with the notification and integration requirements. Branch `spec/control-panel-meetings`, based on `plan/initial` at f5434d1. This is a spec plus mockups, with no app code. `PLAN.md` holds the research and architecture. This spec decides what the product does, what it looks like, and what the first build contains. Where the two disagree, this spec wins. [Where this spec changes PLAN.md](#where-this-spec-changes-planmd) lists the differences.

## Summary

- showtell records the screen with your voice, and in Meeting mode with the call audio too. You can draw on the screen while it records. When you stop, it writes a folder that coding agents read: video, a transcript with word times and speakers, your drawings and marks as data, key frames, captions, and a README.
- Meetings are a first-class mode. Meeting mode records the mic and the system audio as separate tracks. It shows a live transcript on screen, labelled YOU and CALL. After the call, you can attach the meeting app's own transcript (Zoom, Teams, VTT, SRT, timestamped text). showtell aligns that transcript to the recording and uses its speaker names.
- The control panel is one light window. It holds setup, the library, processing and review. While you record, a dark capsule floats on screen with the timer and controls. The drawing toolbar and the transcript overlay float beside it.
- Global shortcuts use one chord per OS plus a letter. The chord is `⌥⇧` on macOS and `Ctrl+Alt+Shift` on Windows and Linux. Space starts and stops a recording. D toggles draw mode, P pauses, M marks a moment, T toggles the transcript overlay, and A shows the panel.
- When processing finishes, a native OS notification says the transcript is ready. It offers Open review, Copy for agent and Send to the user's chosen app. If processing fails, the notification says so and offers Retry. An in-app toast covers systems where notifications are off or unavailable.
- The user picks which LLM apps showtell integrates with: Claude Code, Codex, Cursor, Claude Desktop, ChatGPT desktop, Gemini CLI, Antigravity, any MCP client, or clipboard only. The choice sets where the notification's Send to goes, and decides which MCP and skill installers run. Copy for agent does not depend on it: it copies one prompt that works in any agent.
- `showtell mcp` is a local stdio MCP server with read-only tools over the library: list, fetch, transcript ranges, annotations, frames near a time, search. The CLI gets matching scriptable commands with `--json`, a `watch` stream, and `showtell integrate <app>`. Nothing listens on a network port and nothing is uploaded.
- The first reviewable build targets Linux X11, because that is the first desktop it is tested on. It records with ffmpeg, draws with freeze-and-mark (this desktop has no compositor), and transcribes on CPU. It also imports transcripts and has the full review and "copy for agent" flow.
- The look is a light Treg base (off-white dot grid, mint glow, black terminal panel) with Jev chrome (black title bars, bevelled retro dialogs, dithered magenta and cyan clouds). All text but the prompt for the agent is set in one typeface, Geist. The app mark is `assets/logo/logo.svg`.

## Goals

1. One recording gives an agent everything it needs. That means what was said and by whom, what was drawn and marked, and the frames, all on one clock.
2. Meetings become agent input. A design review or bug triage call turns into the same bundle as a solo walkthrough.
3. Everything stays on the machine. Capture, transcription and storage are local. Nothing is uploaded.
4. You never leave the app you are recording. Start, draw, mark, pause and stop all work from global shortcuts.
5. One bundle format on macOS, Windows and Linux, with the same fields everywhere.
6. The agent the user already works with can reach recordings without copy and paste, through MCP where the app supports it, and the user hears when a recording is ready.

v1 leaves out cloud sharing, bots that join calls, calendar integration, video editing beyond what review needs, and summaries written by an LLM inside the app. The agent that reads the bundle does the summarising.

## Meeting transcripts

showtell also records meetings: it shows a live transcript over the screen while the call runs and keeps the transcript with the recording.

### What the request means

This spec reads the request as five capabilities:

1. **Record a meeting.** Capture the screen, the mic and the system audio. The mic and system audio stay separate tracks.
2. **Transcribe both sides on-device.** Mic speech is YOU and system audio is CALL. Named speakers come from an imported transcript.
3. **Overlay the live transcript on screen** while recording, as a side panel or a caption bar.
4. **Import the meeting app's transcript** (VTT, SRT, Zoom, Teams, timestamped text). Align it to the recording and use its speaker names.
5. **Overlay a transcript after the fact.** Attach a transcript to an existing bundle, or import any video plus a transcript into a new bundle. The overlay is a `captions.vtt` sidecar and a soft subtitle track in `video.mp4`, which every player can show. Burned-in captions come later.

Assumptions:

- "etc." covers other long talks, such as interviews, lectures and demos. They use Meeting mode, and there is no separate mode for them.
- The user is allowed to record the call. showtell shows a recording capsule, and the first meeting recording shows a one-time reminder to tell the other people. showtell never joins or announces itself in a call.
- Headphones give the cleanest result. Without them, the mic hears the call too, and a dedupe pass removes the echoed words.
- Live text is a draft. The transcript written after stop replaces it.
- On-device speaker separation within the call audio (diarization) is not in v1. Remote speakers are CALL until an import names them.

### How it works

**Capture.** In Meeting mode, the recorder opens three inputs on one clock: the screen, the mic, and the system audio.

| OS | System audio source |
|---|---|
| macOS 15+ | ScreenCaptureKit audio, with `excludesCurrentProcessAudio` |
| Windows 11 | WASAPI loopback on the default render device |
| Linux | The monitor source of the default sink (`<sink>.monitor`) through PulseAudio or PipeWire |

`video.mp4` gets one AAC track that mixes both. The transcriber reads `audio/mic.wav` and `audio/system.wav`, which are 16 kHz mono each.

**Live transcript.** Every 1.5 s, the live pass transcribes the last 6 s of a mono mix of both inputs, so one run of the model hears both sides. Without system audio the mix is the mic alone. It commits a word once two passes in a row agree on it. Each word takes the speaker of the louder input over its time span, YOU for the mic and CALL for system audio. When the speech model is still loading, the live pass starts once it is in memory. The overlay shows committed words bright and draft words dim. The latency target is 3 s from speech to a committed word on an 8-core CPU. That number is a target, not a measurement, and build milestone B7 measures it. Live text goes to the recording's work folder for crash recovery and is not part of the bundle.

**Final transcript.** After stop, the final pass transcribes `mic.wav` and `system.wav` separately and merges the words by time. The dedupe pass then drops a mic segment when 70% or more of its words also appear in an overlapping system segment and the mic level was at least 10 dB lower. Both thresholds are starting values to tune.

**Import and alignment.** The importer parses the file into cues with optional speaker names. It spreads each cue's words evenly over the cue's time span. It then searches offsets from -120 s to +120 s in 100 ms steps. For each offset, it counts the imported words that match an on-device CALL word within 600 ms. It takes the best offset and refines it in 20 ms steps. If fewer than 20% of the imported words match, Review flags the alignment as low confidence and offers an offset slider.

**Which text wins.** On-device words stay the canonical text, because they carry word times. The import supplies names. Each CALL segment takes the speaker of the imported cue that overlaps it most. A segment with no overlapping cue stays CALL. With no on-device call audio, the imported cues become the transcript, and `granularity` is `"cue"`. This happens when you import a Zoom cloud recording, for example.

### Transcript sources

| Source | When it runs | Timing | Speakers | Stored as |
|---|---|---|---|---|
| Narration (mic) | After stop, plus live when the overlay is on | Word, ms | YOU | track `mic` |
| Call audio (system) | After stop, plus live in Meeting mode | Word, ms | CALL, or names from an import | track `system` |
| Imported file | When you attach or import it | Cue, ms | From the file | track `import`, original file kept in `imports/` |

The importers in v1 handle these formats:

- **WebVTT.** A speaker comes from a `<v Name>` voice tag (Teams) or a leading `Name: ` (Zoom).
- **SRT.** A speaker comes from a leading `Name: ` when the cue has one.
- **Timestamped text.** Lines like `[00:12:03] Name: text` or `Name  00:12:03` followed by text, as in Otter and Meet exports. When timestamps are sparse, alignment leans on on-device words.
- **showtell `transcript.json`**, so bundles round-trip.

An unknown format fails with a message that quotes the first three lines of the file.

## Control panel

The control panel is a Tauri 2 window, 1280x800 by default and 960x640 at minimum. It has a header with the logo, an "On device" badge and a Library button, and a main area that shows setup, processing or review. During a recording, the panel hides itself and three floating windows take over: the capsule, the drawing toolbar and the transcript overlay. A tray or menu-bar item offers Start, Stop, Show panel and the five newest recordings.

### States

The recorder is one state machine in the core. The panel and the floating windows render whatever state the core reports.

| State | What you see | Leaves by |
|---|---|---|
| Idle | Panel with setup and Library | Start (Space chord or button) to Countdown, or straight to Recording when the countdown is Off |
| Countdown | Capsule counts down the chosen seconds, 3, 2, 1 by default. Esc cancels | Timer to Recording. Esc to Idle |
| Recording | Capsule with timer, mode, meters and buttons. In Meeting mode, also the transcript overlay | D chord to Drawing. P chord to Paused. Space chord to Processing |
| Drawing | Recording, plus the toolbar. The pointer draws instead of clicking | D chord or Esc back to Recording |
| Paused | Capsule turns amber and the timer stops. Drawing is off. Video and audio stop | P chord to Recording. Space chord to Processing |
| Processing | Panel shows steps and progress | Done to Review. A failure shows a retry |
| Review | Panel shows the bundle with transcript, annotations, frames and "Copy for agent" | New recording to Idle. Transcribe again, when transcription failed, to Processing |
| Error | A retro dialog names the failed step and offers Retry | Retry to the state that failed, or Idle |

**Starting.** Start looks at the screen once: it lists the sources, resolves the saved one, and builds the capture settings, which the recording then uses when the countdown ends. A window that moves during the countdown is recorded where it was at Start. The countdown is `countdown_s` in `settings.json`, 0 to 3 seconds and 3 by default, and a value this version cannot read keeps the default. With 0 there is no countdown screen. On X11 with 12 windows open, the first frame is grabbed about 0.15 s after Start: about 0.04 s to list the sources and 0.1 s for ffmpeg to start.

**A saved source that is gone.** Window ids are reused, so the saved window is the one under its id only when the app is the same. When that id is gone, as after the app restarted, showtell takes the one open window of the saved app (any case) with the saved title. It records that window and saves its new id, so the next start finds it at once. A title that changed, or two or more windows with the saved title, are not guessed between, because either could be another window. `showtell check` finds a recorded window by the same rule. Then, as for a monitor that is gone or a window that closed, the main display records for this recording only and the saved choice stays. Each case puts one sentence on the capsule and the setup stage, such as `Window "Firefox — Checkout" was closed and opened again; recording it.` or `Window "Firefox — Checkout" is no longer open, and 2 Firefox windows have its title; recording HDMI-1 instead.`

Meeting mode is not a separate state. It is a setting that holds through Recording, Drawing and Paused. It turns on system audio, the live transcript, and the transcript overlay. Paused time is cut from the video, and the manifest records where each pause happened. One processing job runs at a time. A new recording may start while one processes, and its processing waits in a queue.

### Idle setup and the library

![Control panel, idle: the stage shows what will record and the rail holds the settings](design/refs/b2-side-rail.png)

The setup screen answers "what will be recorded" first. The design picture above is the reference; it shows macOS, and the app follows it on every system with the differences noted here.

- **Stage.** The chosen monitor or window is the title, with its size and aspect ratio. Below it is a live preview of exactly that source. A row of cards follows: one per monitor (number, name, size and a live thumbnail), then **Window**, which opens a list of open windows above it, then **Region**, disabled with "Not yet". The chosen card is the one with the coral border. A saved monitor or window that is gone keeps its card and name, tagged "Not connected" or "Closed", with a sentence that says what records instead. When the cards do not fit one row, they first drop their thumbnails, then wrap.
- **Live preview.** On Linux X11 and on macOS the panel asks the backend (`preview_source`, with the source's area, kind and id) for a JPEG still of the source that would record about once a second, sized to the preview, and for each other monitor's thumbnail every 15 s. The X server does the shrinking on Linux; on macOS `showtell-sck still` has ScreenCaptureKit shrink the display or window, and says so when Screen Recording is off, which the stage shows as a failed preview with the setting to turn on. A still that looks the same as the last one is answered without an image, so an idle screen costs almost nothing. One request per source is in flight at a time, at most two grabs run at once, and nothing is grabbed unless the panel is visible, idle and on the setup screen. A source whose still fails says so only on its own card or preview. While a window is the source, the panel also lists the open windows again after its preview changes, at most every 3 s, and every 15 s on an unchanged screen, so the preview follows a window that moves and the stage says when it closes. Elsewhere the command answers "not available" and the stage shows a still card with the source's name and the reason. The enlarge button gives the preview the rail's room; Escape puts it back.
- **Rail.** "Recording mode" with Walkthrough and Meeting and one line on what each does. Then a row each for the microphone (always recorded, with the one that records and **Change**, see [The microphone](#the-microphone)), System audio (a switch) and Live transcript (a switch, "On this device", with its Side panel or Caption bar layout when on). Then option rows, each a label over a segmented control: **Detail**, with Full and Light and one line on what the choice means, then Resolution. The Start button sits at the bottom with the real start shortcut in keycaps. Beside it a stopwatch sets the countdown: 3 s, 2 s, 1 s or Off. Three summary lines say what will record and at what size, with which audio and transcript, and in which detail. All of this is always in view: the rail tightens below 800 px of height, and a long source name in the summary ends in an ellipsis beside its size.
- **Clicks and apps.** A switch under Speech model, on unless turned off, and saved as `steps` in `settings.json`. On, a recording notes the app in front, its window title and each click as [repro steps](#repro-steps). Off, nothing is watched and the bundle has no steps.
- **Speech model.** A row under Live transcript names the model that transcribes, language first ("English only · Parakeet TDT 0.6B v2"), with a **Change** button. It opens a dialog that lists every model with whether it is English only or Multilingual, its size and licence, and whether the file is on this computer or downloads on first use. A click chooses one. **Add model…** opens a form (name, file or https URL, language, optional note, optional SHA-256) and **Remove** appears on the models the user added. See [Speech models](#speech-models).
- **Detail.** How closely showtell looks for changed screens when it takes the key frames. Full saves the [screenshot cadence](#screenshot-cadence) `balanced`, and Light saves `lite`. The settings file can also hold `heavy` or a number of seconds. Then neither choice is pressed, the line under them says how often it checks and how many screenshots it keeps at most, and the saved value stays until the user picks Full or Light.
- **Library.** The header's Library button shows how many recordings there are and opens a drawer with the bundles in `~/Recordings/showtell`, newest first, each with a thumbnail, title, mode and duration, and "Import video and transcript…" at its foot.

Everything needed to start shows without scrolling at 1280x800 and at 960x640. The window list, the drawer and the enlarged preview close with Escape and return focus to the button that opened them.

### Recording and draw mode

![Recording in Walkthrough mode with draw mode on](design/mockups/png/b-recording.png)

The capsule floats at the top centre of the recorded display. You can drag it. It shows the blinking record dot, the timer (m:ss, then h:mm:ss after an hour), the mode, the level meters, and the buttons for draw, mark, pause and stop. In draw mode, the toolbar appears at the bottom centre and the pointer draws.

| Tool | Key in draw mode | Records |
|---|---|---|
| Pen | P | `ink`, style `pen` |
| Highlighter | H | `ink`, style `highlighter` |
| Box | B | `box` |
| Arrow | A | `arrow` |
| Spotlight | S. Press S again to switch rectangle and ellipse | `spotlight`. Everything outside the shape dims to 55% |
| Colour | 1 coral `#FF514D`, 2 amber `#FFC53D`, 3 cyan `#22B8F0` | `color` on the next mark |
| Undo | Ctrl+Z, or ⌘Z on macOS | Removes the last mark from the record |
| Clear all | C. Undo restores it | Sets `t_cleared` on every visible mark |
| Leave draw mode | Esc or the D chord | Ends Drawing |

These keys work only while draw mode holds the keyboard. The global chords keep working. Marks stay on screen after you leave draw mode until you clear them. With freeze-and-mark, marks clear when you leave draw mode, and `t_cleared` records that moment.

**Mark a moment.** The M chord adds a `mark` annotation at the current time, with no drawing. It is for meetings, where you cannot stop to draw. In draw mode, M places the flag at the pointer. You can add a label to a mark in Review. Every mark gets a key frame.

**How the overlay draws, per desktop.**

| Desktop | Draw surface | Overlay in the video |
|---|---|---|
| macOS, Windows | Transparent click-through window above everything | Excluded. Frames get ink from the core renderer |
| Linux with a compositor (KDE, wlroots, X11 with compositing) | Transparent window. Layer-shell on Wayland, override-redirect on X11 | Burned in |
| Linux without a compositor, and GNOME | Freeze-and-mark. A full-screen window shows the last frame and you draw on it. Recording continues | Burned in |

`video.overlay` in the manifest says which case applies, so readers never branch on the OS.

A new window takes about a second to react to the pointer, and strokes made before that are lost. So with freeze-and-mark the window for the next drawing is made ahead of time, hidden: when the recording starts, and again each time you leave draw mode or resume. The D chord then only takes the still and shows the window, which accepts strokes after about 200 ms at 1920x1080 and 320 ms at 3840x2160. Each drawing gets a window of its own, because a window that is shown again shows its last picture first, and that would be in the video.

### Meeting mode and the live transcript overlay

![Meeting mode with the live transcript overlay](design/mockups/png/c-meeting.png)

The overlay docks to the right edge of the recorded display, 360 px wide. It lists lines with a mono time, a speaker chip and the text. Marks appear inline. The current line shows draft words dimmed with a block cursor. The header has Pin, Hide and the T chord. The other layout is a two-line caption bar at the bottom centre (state 09 in the states sheet). You pick one in settings, and the side panel is the default. The overlay never takes focus.

The capsule in Meeting mode shows separate YOU and CALL meters and an overlay toggle. If the CALL meter stays flat for 10 s while recording, the capsule shows "No call audio" so the user can fix the source before the call is lost.

### The microphone

**Choosing one.** The Mic row's **Change** opens a dialog that lists **System default**, with the microphone that is the default now, and then every microphone. On Linux they are the sources `pactl list short sources` lists, without the `.monitor` sources, which are the sound of outputs that system audio records. On macOS `showtell-sck info` lists them as `mics`, from `AVCaptureDevice.DiscoverySession`, by each device's unique ID. A click saves the choice under `mic` in `settings.json`, with its id and name, or `null` for the system default, which a settings file from before has. The dialog asks for the list again when it opens.

**When it is gone.** A saved microphone that is not connected keeps its name in the rail, as `Not connected: Yeti Stereo Microphone`, and in the dialog, tagged "Not connected". A recording that starts then records the system default, and the capsule says so: `The microphone "Yeti Stereo Microphone" is not connected, so the system default records: MacBook Pro Microphone.` The saved choice stays, so the microphone is used again once it is back.

**When it cannot be recorded.** The screen records on and the mic track is silence, so the tracks keep their places. On Linux each segment first asks `pactl` whether the source is there. When it is not, or no sound server answers within 2 s, ffmpeg reads silence in its place, so a sound server that hangs does not hold up the start. Without `pactl` to ask, ffmpeg tries the source, and when it gives up on it, which it does within a second, it starts again with silence. On macOS `showtell-sck capture` records silence when Microphone permission is off, when no microphone or not the chosen one is there, or when it cannot be opened, and says why after `ready` (`ready no-mic: ...`). `session.json` keeps the reason for each segment (`mic_missing`), the capsule says it (`No mic audio: the microphone "mic" is not connected. The screen records on.`), and the bundle has it as the mic track's `missing`, with where it was missing when that is not all of the recording. A mic that was missing throughout is not transcribed.

**When nothing comes from it.** If the mic stays below -70 dBFS for 10 s while recording, which a muted, unplugged or wrong input does and a live mic in a quiet room does not, the capsule shows "No mic audio" in place of the mic meter, or "No mic" in place of YOU in Meeting mode, with why in its tooltip. It shows at once when the mic cannot be recorded, and goes away when sound comes or the recording pauses.

### Paused, processing and errors

![Capsule and overlay states](design/mockups/png/e-states.png)

Paused turns the capsule amber and freezes the timer. Processing runs these steps in order: finalise the video, transcribe, merge and dedupe, align imports, pick key frames (which also [looks through the video for scene changes](#screenshot-cadence)), render frames and the contact sheet, then write `captions.vtt`, `README.md` and, last, `manifest.json`. The panel shows each step with progress and an estimate. An error dialog names the step that failed and keeps the raw capture, so Retry resumes from that step.

**When transcription fails.** The bundle is made anyway, because the drawings and frames carry most of what the agent needs. The step shows as failed with why, the rest run, and the bundle has an empty transcript, `transcript.error` in the manifest, and a line in `README.md`: `No transcript: transcription failed (why). Processing the recording again fills it in.` Review shows the same line with **Transcribe again** while the capture is kept in `.work/`, which processes it again from Review. `showtell process <work_dir>` does the same and fills the words in. `showtell validate` prints the line as a warning.

**When the capture ends by itself.** ffmpeg can fail at the start, or die later. The app looks four times a second and then stops the recording. If anything was recorded, also before a pause, it makes the bundle of that and a dialog says that the recording was cut short and why. If nothing was, the error dialog gives ffmpeg's last words.

**When showtell goes away.** A capture never outlives the process that started it.

- **Asked to leave while recording.** The panel is closed, or the app gets SIGTERM, SIGINT or SIGHUP, as at logout. It stops the capture, keeps it in `.work/`, and exits without processing it. `showtell record` does the same on Ctrl-C, and prints the command that makes the bundle.
- **Killed or crashed.** The capture ends at the same moment. Linux kills ffmpeg when the process that started it is gone. On macOS `showtell-sck` stops when its stdin closes, and ffmpeg then finishes its file.

`showtell process <work_dir>` makes a bundle from either one. `session.json` names each segment from the moment it starts, and ffmpeg writes its file out every second, so only the last second or so is missing after a sudden death. A segment that nobody stopped has no stop time and ends where its files do. The app does not yet look for unfinished captures when it starts.

### The picture of a drawing

A drawing's `t_end` is the moment the pointer is released. The last part of the stroke reaches the video later, once the draw surface has painted it and the screen was grabbed again. On a 3840x2160 display without graphics acceleration that took 45 to 110 ms. So its key frame, its crop and its exact frame are taken 250 ms after `t_end`, or earlier where the picture would change:

- Before the drawing is cleared: 67 ms, two video frames, before `t_cleared`.
- When the next drawing starts, unless both share the frame.
- Before the end of the video, by the same 67 ms.

It is never earlier than `t_end`, unless the video ends there. Drawings do not fade, so nothing else limits it. Drawings at most 3 s apart share one frame, taken once the last one is finished. A mark's frame is at its `t`. `t_start`, `t_end` and `t_cleared` are still the moments of the user's actions, and bundles from before this keep their frames at `t_end`.

### Screenshot cadence

Agents look at the key frames, not the video. A user who clicks through screens without drawing still needs pictures of them, so processing also takes a key frame when the screen changes. The screenshot cadence says how often it looks. The panel offers two of them, as **Detail**:

| Cadence | In the panel | Looks every | Always catches a screen that stays up for | Key frames, at most |
|---|---|---|---|---|
| `lite` | Light | 2 s | 4 s | 20 |
| `balanced` (default) | Full | 0.5 s | 1 s | 20 |
| `heavy` | | 0.25 s | 0.5 s | 40 |
| Seconds | | 0.2 to 10 s | twice the interval | 40 below 0.5 s, otherwise 20 |

The setting is `screenshot_cadence` in `settings.json` and `--cadence` on `record`, `process` and `import`. Both take `lite`, `balanced`, `heavy` or a number of seconds such as `1.5`, which can be a string or a plain number in JSON. A recording keeps the cadence it was made with, so Retry uses the same one. A setting whose value this version cannot read keeps its default, the others stay as saved, and the panel shows what is in force. A kept capture with such a cadence is processed as Balanced.

**What counts as a change.** After the video is final, one ffmpeg pass shrinks it to a small greyscale picture at each interval, with cells 12 UI pixels wide. Each picture is compared with the last key frame. A new key frame with the reason `scene_change` is taken when all of these hold:

- Enough cells changed. 144 cells are enough anywhere, which is about 20,000 square UI pixels, or 2.5% of a small window. 48 cells are enough when they lie together in a block at least 8 cells (about 100 UI pixels) wide and high. So a dialog or an open menu passes, also one in the colour of the page, which changes it only at its text, border and shadow. A cursor, a clock, a spinner, a tooltip or one typed line does not.
- The change holds still until the next picture. A fade, a scroll or a window animation is pictured once, when it ends.
- The change is not in a spot that changed five times in the last 30 s. A video in a corner drops out after a few seconds. A block with fewer than 144 changed cells does not count either when something moved in it more than five times in that time, as a small webcam does. A change across at least a third of the screen always counts, so clicking quickly through pages does not drop out.

A screen that keeps moving over at least a third of its area, such as a full-screen video, is pictured once every 20 intervals.

**showtell's own windows do not count.** On X11 the live transcript, the capsule and the draw surface are in the video. While recording, the app notes where each of them is four times a second, in `own_windows` in the kept capture's `session.json`. Processing leaves out the cells under them, plus one cell and one second on each side. When such a window moves or goes away, what was under it is compared with what the last key frame showed there, so a page that changed behind it is still found. On macOS these windows are not in the video and nothing is noted. A kept capture from before this has no `own_windows`, and its whole picture counts, as before.

**What fits.** Every annotation group, every mark, the start and the end get a key frame, even when that goes over the maximum. Scene changes take the places that are left. When there are more changes than places, showtell drops them one at a time, always the one whose neighbouring key frames are closest together. The rest stay spread over the whole recording, and a burst of clicks does not push out later screens. Agents read at most 20 images per turn, which is why only a cadence faster than Balanced goes above 20.

**What the bundle says.** `screenshot_cadence` in `manifest.json` holds the `name`, the `interval_ms` and `changes_found`. When `frames` has fewer `scene_change` entries than `changes_found`, the others did not fit and are only in the video. `README.md` says the same in one line and lists each frame with its reason and time. Bundles from before this setting have no `screenshot_cadence`, and their frames show only annotations, marks, the start and the end. The same goes for a bundle whose video ffmpeg could not look through: processing warns and goes on without scene changes.

### Speech models

The speech model is the one thing the user can swap in the transcription step. The catalog, the choice and the user's own models live in `crates/showtell-media/src/models.rs`. The CLI and the app read the same files, so a choice made in one shows in the other.

**Default.** Parakeet TDT 0.6B v2: English only, Q8_0 GGUF, 730 MB, CC-BY-4.0. A person who speaks English downloads one language and nothing else. It gives word times, and on the narration fixture it transcribes the 21 s of speech with the same 58 words as v3.

| Id | Language | Size | Licence | Note |
|---|---|---|---|---|
| `parakeet-tdt-0.6b-v2` (default) | English only | 730 MB | CC-BY-4.0 | |
| `parakeet-tdt-0.6b-v3` | Multilingual, 25 European languages | 740 MB | CC-BY-4.0 | Can drift into English on accented speech |
| `parakeet-tdt_ctc-110m` | English only | 135 MB | CC-BY-4.0 | Fastest and smallest. Less accurate (it hears "fader" for "header" in the fixture) |

All three load in transcribe-cpp 0.6.0, give word times, and fit a computer with 8 GB of memory. Each URL names a Hugging Face commit, and the file's SHA-256 is checked after the download, so a download that is cut short or changed leaves no file behind. Whisper is not in the catalog: transcribe-cpp 0.6.0 gives it segment times only, and a bundle is word-timed. A Whisper GGUF that a user adds is refused when it loads, with that reason.

**Where things are.** `models.json` in the settings folder holds `{ "selected": id, "custom": [...] }`. Files go in `models/` in the data folder. A model that is chosen but gone, or a `models.json` that cannot be read, means the default. `SHOWTELL_MODEL=/path/to/file.gguf` wins over the choice for one process, as before, and is never saved.

**A model of the user's own.** It has an id (made from the name when not given: lowercase letters, digits, `.`, `_`, `-`), a name, a language (English only or Multilingual), an optional note such as "German only", and one source:

- `path`: a GGUF on this computer, read where it is. showtell checks that it exists and starts with `GGUF`. It never copies, moves or deletes it.
- `url`: an `https://` address, with an optional SHA-256. The file is downloaded once, on first use, to `models/custom/<id>.gguf`. Removing the model deletes that copy, and only that copy: a file outside `models/custom`, or a link, is left alone.

Adding does not choose, so adding never starts a download by itself. A built-in model cannot be removed. Removing the chosen model of the user's own goes back to the default.

Commands: `showtell models list [--json]`, `use <id>`, `add <path-or-url> --label NAME [--id ID] [--language english|multilingual] [--note TEXT] [--sha256 HEX] [--use]`, and `remove <id>`. Each takes `--json` and prints the model row as the app gets it. The app has the Tauri commands `list_models`, `set_model`, `add_model` and `remove_model`, and `get_setup` carries the list as `models`. `set_model` loads the model once in the background, so the header says "loading transcriber" until it is ready and a model that cannot transcribe is refused at once. A recording that is already transcribing keeps the model it started with.

**When the model is in memory.** The app does not load the model at launch. It starts loading it when a recording starts, so the countdown hides most of the load, and keeps it while the live pass or processing uses it. They share one copy: whoever asks while a load runs waits for it instead of loading a second copy, and the model never leaves memory while either holds it. Two minutes after its last use it is dropped. The next recording, Retry, Transcribe again or model choice loads it again, and an import needs no model. The app state says `unloaded`, `loading` or `loaded` as `transcriber`, and the header says "loading transcriber" during a load. Measured on Linux with the Parakeet TDT 0.6B v3 Q8_0 model, the app process holds about 170 MB idle after launch, where it held about 710 MB with the model loaded at launch. Transcribing a 25 s recording takes it to about 1.44 GB, where it reached 1.45 GB, and two minutes after the last use it is back to about 230 MB, where it stayed at about 1.32 GB. glibc keeps freed memory for reuse, so the app hands the work buffers back to the system when the live pass ends and when the model is dropped. Without that, the live pass's buffers stayed resident and added about 15 MB to the peak of processing.

### Review and copy for agent

![Review after stop, with transcript, annotations and copy for agent](design/mockups/png/d-review.png)

Review shows the following:

- **Header.** Title (editable), mode, date, duration, resolution, speaker count, marks, frames, the import source and offset, and the transcription time.
- **Player.** Plays the video or a key frame, with captions on.
- **Timeline.** One lane per speaker, plus lanes for annotations and frames. Click to seek.
- **Tabs.** Transcript, Annotations and Frames, with search. Transcript rows show inline tags for the marks and drawings made during that line. Click a row to seek.
- **Actions.** Copy path, Reveal in folder, Export captions .vtt, and Attach transcript….
- **The "Give this to your agent" panel.** It shows the prompt that will be copied, and **Copy for agent**. There is no task field: the prompt only tells an agent how to reference the recording's files. The prompt shows whole when the window has room for it, and scrolls when it does not.

"Copy for agent" copies the prompt exactly as shown. It is the same for every agent, and the user pastes it into the chat they have open. The user adds their own request in the chat, before or after the paste:

```
Read the recording with these commands, starting with the first. To see the screen, open the pictures of what was drawn or marked, and others only if you need them.

showtell show <id>
  what was said, drawn and on screen, in time order
showtell marks <id>
  each drawing and mark, with its words and picture
showtell frames <id>@a1 --crop
  a close-up of a1, if it is hard to read

If showtell or the recording is not found, read <bundle>/README.md
```

The id is the one in the manifest, which the [CLI](#cli) finds from any folder. The last command names the first drawing or mark that has a place on screen. It is left out when there is none, and so is `marks` when nothing was drawn or marked. The path in the last line is absolute, for an agent without `showtell` on its `PATH`, or one whose `SHOWTELL_LIBRARY` is another folder. The prompt holds no speech, mark labels or pictures from the recording. A toast confirms the copy.

### Transcript-ready notification

When a recording leaves Processing, showtell tells the user. This covers Meeting, Walkthrough and Import. The notification id is the bundle id, so a retry replaces the earlier notification instead of stacking a second one.

| Event | Title | Body | Actions |
|---|---|---|---|
| Bundle written | Transcript ready | `<title> · <duration>`, for example "Checkout sync with Priya and Sam · 23:41" | **Open review** (also the click action), **Copy for agent**, **Send to** followed by the default app's name |
| A processing step failed | Processing failed at `<step>` | `<title> · the recording is saved` | **Retry** (also the click action), **Open** |

- **Copy for agent** copies the same prompt as the Review button.
- **Send to** does the same copy, then brings that app to the front: `open -b` on macOS, the app's executable or AUMID on Windows, and its `.desktop` file through `gtk-launch` on Linux. For a CLI app, it opens nothing and the toast says "Paste it into your agent's chat". showtell never types into another app.
- **Retry** resumes from the failed step, because the raw capture is kept. A failure never writes `manifest.json`, so agents and the MCP server never see a half-written bundle. The Library shows the recording as "needs retry".
- Cancelled recordings send nothing.

Each OS gets its own native backend:

| OS | Backend | Action buttons | Needs |
|---|---|---|---|
| macOS | `UNUserNotificationCenter` with a category for each event, through the `objc2` bindings | Yes | A signed `.app` bundle with a bundle id. Permission is requested in onboarding. Unsigned `cargo run` builds fall back to the toast |
| Windows | A WinRT toast through `ToastNotificationManager`. Buttons activate `showtell://` URLs | Yes | An AppUserModelID registered by the installer's Start menu shortcut. Dev builds without it fall back to the toast |
| Linux | `org.freedesktop.Notifications` over D-Bus through the `notify-rust` crate | Only when the server lists the `actions` capability. Otherwise only the click action is offered | A notification server, such as GNOME Shell, KDE Plasma, `xfce4-notifyd`, `dunst` or `mako` |

**The in-app fallback.** showtell uses the in-app toast and a dot on the tray icon in these cases: the OS has no notification server, the user denied permission, the OS call fails, or the panel is focused and already showing that recording. The tray menu also gains a "Transcript ready" item with the recording's title. This machine has `libnotify4` but no notification server, so it gets the fallback until `xfce4-notifyd` is installed.

**Settings › Notifications** has these controls:

- When a transcript is ready, notify for all recordings (default), meetings only, or never.
- Show the title in notifications, on by default. Turn it off and the body becomes "Recording ready", so a title never shows on a lock screen.
- Failure notifications follow the same switch. They are never sent when the switch is off, but the toast and the tray dot still appear.

Every ready or failed event also goes to `showtell watch`, so scripts get the same signal as the user.

## LLM app integrations

![Settings, integrations and the transcript-ready notification](design/mockups/png/f-integrations.png)

The user chooses which LLM apps showtell integrates with. showtell gives those apps an MCP server and CLI tools.

### Where the user chooses

- **First run.** After permissions, onboarding shows the integrations grid. Detected apps are ticked, and the user picks a default target. Skip leaves clipboard only.
- **Settings › Integrations.** The same grid at any time. **Preview changes** shows each file or command the installer would touch, as a diff. **Apply** runs the installers for every ticked app.

Each app card shows whether the app was detected and what showtell installs there. Detection checks a binary on `PATH`, an app bundle or install folder, and the app's config folder. Detection only decides the starting tick. A user can tick an app showtell did not detect.

The choice is stored in `~/.config/showtell/settings.json`, or the OS equivalent:

```json
{
	"integrations": {
		"enabled": ["claude-code", "codex", "cursor"],
		"default_target": "claude-code",
		"installed": { "claude-code": { "mcp": "user", "skill": "~/.claude/skills/showtell/SKILL.md", "at": "2026-12-17T08:02:11Z" } }
	},
	"notifications": { "when": "all", "show_title": true }
}
```

### What integration means for each app

One registry in `showtell-core` describes every app: its id, how to detect it, its MCP installer, and its instruction file. The settings grid, `showtell integrate` and the notification's Send action all read it. Adding an app means adding one registry entry.

| App | MCP entry | Skill or rules file |
|---|---|---|
| Claude Code | `claude mcp add -s user showtell -- <abs>/showtell mcp` | `~/.claude/skills/showtell/SKILL.md` |
| Codex | `codex mcp add showtell -- <abs>/showtell mcp`, which writes `~/.codex/config.toml` | `~/.codex/skills/showtell/SKILL.md` |
| Cursor (renamed Grok Build on 2026-11-30, per PLAN.md) | `mcpServers.showtell` in `~/.cursor/mcp.json`, with `"type": "stdio"` | `~/.cursor/skills/showtell/SKILL.md` |
| Claude Desktop | `mcpServers.showtell` in `claude_desktop_config.json`, under `~/Library/Application Support/Claude/` or `%APPDATA%\Claude\` | None |
| ChatGPT desktop | None. Its connectors take remote servers, and showtell does not open a network port | None |
| Gemini CLI | `mcpServers.showtell` in `~/.gemini/settings.json`. `GEMINI_CLI_HOME` takes the place of `~` | `~/.gemini/skills/showtell/SKILL.md` |
| Windsurf (Devin Desktop since 2026-06-02) | `mcpServers.showtell` in `~/.codeium/windsurf/mcp_config.json`, which Devin Desktop and Devin CLI also read | `~/.codeium/windsurf/skills/showtell/SKILL.md` |
| VS Code with Copilot | `mcpServers.showtell` in `~/.copilot/mcp-config.json` (`$COPILOT_HOME`), with `"type": "stdio"` and `"tools": ["*"]`, which Copilot CLI shares | `~/.copilot/skills/showtell/SKILL.md` |
| Antigravity | Its MCP config file. The path is confirmed on a real install before the writer is enabled | None |
| Any MCP client | Prints the stdio command and a `{"mcpServers": {...}}` snippet to copy | None |
| Clipboard only | None | None |

The Claude Code and Codex commands were checked against `claude mcp add --help` (Claude Code 2.1.325) and `codex mcp add --help` (codex-cli 0.177.4) on a Linux test machine. The Cursor, Gemini CLI, Windsurf and VS Code paths and shapes follow each app's documentation as of December 2026, and are the same on macOS, Linux and Windows under the home folder. VS Code's per-profile `mcp.json`, with its `servers` key, belongs to its Local agent, which VS Code deprecates for February 2027, so showtell writes Copilot's own file. Every one of these apps reads a skill from a `skills/<name>/SKILL.md` in its folder, so they all get the skill file rather than a rule or a block in an instruction file that is read in every session. The other paths are unconfirmed until B12 checks each one on a real install. Until an app's path is confirmed, its installer prints the snippet and does not write the file.

The skill file and the marked rules blocks all carry the same short text. It tells the agent that showtell recordings exist, to call `get_brief` or `search_transcripts` when the user mentions a recording or meeting, and to read `README.md` first when it gets a path. As built for Claude Code and Codex, the text names the commands, which print short text, and names the MCP tools too when the server is registered.

### Installer rules

- **Idempotent.** Running an installer twice gives the same file. It adds or updates only the `showtell` entry and keeps every other key, comment and server. Marked text blocks sit between `<!-- showtell:begin -->` and `<!-- showtell:end -->`.
- **Safe.** The first write backs the file up to `<file>.showtell-backup`. Writes are atomic, through a temp file and a rename. A file that does not parse is left alone, and the installer reports it.
- **Reversible.** `showtell integrate <app> --remove` deletes only showtell's entry and block. A skill file whose frontmatter the user changed stays, without the block.
- **The app's own CLI wins, for Claude Code and Codex.** Their installer calls their `mcp add` command. For the others it edits the file, also for Gemini CLI, whose `gemini mcp add` writes the same file and is not needed to read it. If the app refuses the new entry, the one that was there before stays or is put back.
- **Absolute paths.** Config entries name the absolute path of the installed `showtell` binary, so they work without `PATH`.
- **The library folder goes along.** If `SHOWTELL_LIBRARY` is set, the installer adds `--env SHOWTELL_LIBRARY=<dir>`, because Codex starts a server without the user's variables.

**Built so far: Claude Code, Codex, Cursor, Gemini CLI, Windsurf and VS Code.** The skill file follows the rules above.

For Cursor, Gemini CLI, Windsurf and VS Code, showtell writes `mcpServers.showtell` itself. It sets `command` and `args`, adds what the app needs (`type`, `tools`) when the entry lacks it, and adds `SHOWTELL_LIBRARY` to `env`. Anything else on the entry stays, such as `disabled` or another variable. The other keys and servers in the file keep their order, and the file keeps its indent and line ends. A file that is not plain JSON, such as one with comments or a trailing comma, or whose `mcpServers` or `showtell` is not an object, is left alone: the installer names it, writes the skill file without the tools, and exits with 1. `--remove` takes the entry out, then `mcpServers` if it is empty, and deletes the file if nothing is left. `--dry-run` prints only showtell's entry, never the rest of the file, which may hold other servers' tokens. These apps have no plugin, so `--plugin` is an error.

For Claude Code and Codex, the app's command writes its own settings, so showtell makes no backup of those. An entry that differs from the wanted one is removed and added again, with its variables kept and any other setting on it lost. To see the current entry, showtell reads `mcpServers.showtell` in `.claude.json`, because `claude mcp get` would start the server, and runs `codex mcp get showtell --json`. If `claude` or `codex` is not on `PATH`, only the skill file is written, and the installer says so. If the app's command fails, the skill file is still written, without the tools, and the exit code is 1. If the skill file is not showtell's, nothing is changed at all.

**Plugins.** `showtell integrate <app> --plugin` installs showtell as a plugin of Claude Code or Codex instead. The repository holds the plugins in `plugins/claude-code` and `plugins/codex`, with a marketplace file for each app (`.claude-plugin/marketplace.json`, `.agents/plugins/marketplace.json`), and the binary carries the same files. The command writes them to `showtell-plugin` in the app's folder, with a `.mcp.json` that names the running binary and keeps `SHOWTELL_LIBRARY`, and runs the app's own plugin commands (`claude plugin marketplace add` and `install`, `codex plugin marketplace add` and `add`). Files get the same backup and refusal rules as the skill file, and a marketplace named `showtell` that points elsewhere is left alone. The plugin replaces the MCP entry and the skill file that the plain installer wrote, which `--plugin` takes out. `--plugin --remove` uninstalls it, removes the marketplace it added and deletes the files that are as showtell wrote them.

## MCP server and CLI

### MCP server

`showtell mcp` speaks MCP over stdio. Each client starts its own copy, which reads the library and exits with the client. It never opens a socket, only lists complete bundles, meaning those with a `manifest.json`, and writes nothing to a bundle but the frames and crops it extracts into `.cache/`. Recording ids are the manifest `id`. Every tool also accepts `latest`, the start of an id, a folder name or a path, and `<id>@<moment>` as the [CLI](#cli) does.

**Protocol.** The JSON-RPC loop is written by hand on `serde_json`, because a read-only server with ten tools needs no async runtime, which the official Rust SDK (`rmcp`) would bring. It implements [MCP 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28), in which every request names its version and there is no handshake. It also answers `initialize` for clients of 2025-11-25 and 2025-06-18, and offers 2025-11-25 to a client that asks for anything older. Codex 0.177.4 and Claude Code 2.1.353 both try 2026-07-28 first.

| Tool | Input | Returns |
|---|---|---|
| `get_brief` | `id` (`latest`), `budget_tokens` (8000, at least 1000), `max_edge` (1568), `format` (`jpeg` or `png`) | Content in this order: a JSON object `{id, budget_tokens, estimated_tokens, pictures, left_out[], more_left_out, problem}`; the timeline as `showtell show` prints it; then pictures, each after its row as in `get_frame`. See [the brief](#the-brief) |
| `wait_for_recording` | `after` (an id or `none`), `timeout_ms` (30000, at most 600000), `mode`, and `budget_tokens`, `max_edge`, `format` as in `get_brief` | The brief of the newest recording that finished after `after`, or while waiting. After the timeout, an error that names the `after` to call again with. See [the brief](#the-brief) |
| `list_recordings` | `limit` (20), `mode`, `since` (an age such as `7d`), `query` (words in the title) | Summaries: `id`, `title`, `mode`, `created_at`, `duration_ms`, `speakers`, `marks`, `path` |
| `latest_recording` | `mode` | The same as `get_recording` for the newest bundle |
| `get_recording` | `id` | `manifest.json` with absolute paths, and the `README.md` text. For `<id>@<moment>`, the same as `showtell show --json` |
| `get_transcript` | `id`, `start_ms`, `end_ms`, `speakers[]`, `tracks[]`, `format` (`segments`, `words` or `text`) | The matching slice of `transcript.json` |
| `get_annotations` | `id`, `kinds[]`, `start_ms`, `end_ms` | Annotations, marks included, each with the words around it and the key frame that shows it |
| `get_frame` | `id`, then `frame_id` or `t_ms`, `clean` (false), `crop` (false), `max_edge` (1568), `format` (`jpeg`) | One picture as MCP image content, plus its path, time, annotations and words. `frame_id` also takes the id of a drawing or mark. `crop` needs one, and returns [the area a crop covers](#cli). `clean` returns the copy without drawings, or says that the bundle has none |
| `get_frames_near` | `id`, `t_ms`, `window_ms` (5000), `limit` (4), `max_edge` (1568), `format` (`jpeg`) | Up to `limit` frames as image content, each after its path, time, annotations and words |
| `search_transcripts` | `query`, `speakers[]`, `since`, `limit` (20) | Hits: `id`, `title`, `t_ms`, `speaker`, `text` |

#### The brief

`get_brief` is the one call that replaces `latest_recording`, `get_annotations` and a `get_frame` for each mark. Its answer is held to `budget_tokens` by an estimate: text counts one token to four bytes, and a picture counts its width times its height over 750 after `max_edge` scales it down. The estimate is not a model's count, and the answer says what it estimated as `estimated_tokens`.

The budget is spent in this order, and an item that does not fit in what is left is skipped and the next one that does is tried:

1. The timeline, which is always there. It has the request blocks of `showtell show`. If it alone is over the budget, it is cut at a line and says so. A budget under 1,000 is a usage error.
2. The close-up of each request (`frames/a1.crop.png`), in request order.
3. The key frame that shows each request, in request order.
4. The screen from just before each request was drawn (`frames/a1.before.png`), in request order. A request that is only a mark has none.
5. The other key frames, in time order.

The second line of a request's picture names it, such as `Request 2: the screen just before it was drawn.`, so the agent can match the picture to its block in the timeline. A recording made before request pictures were kept has no requests. Its brief has a close-up of each drawing and mark that has a place on the screen (the area `--crop` cuts) in place of steps 2 to 4, cut from the video into `.cache/` once, which needs ffmpeg. Without ffmpeg those close-ups are left out, and `problem` says why. Then come the key frames that show a drawing or mark, then the others, each in time order.

Pictures are JPEG at quality 85 unless `format` is `png`. A busy 1920x1200 screenshot takes 5 to 10 times fewer bytes as JPEG at 1568 px than as PNG, and a plain interface takes about as many or more, measured on ten screenshots of the app (2.3 times fewer bytes together). A picture costs the same tokens in both, because that follows its size. `max_edge` is 1568 unless given, the longest side that Claude reads without scaling a picture down itself. A frame's row has no words, because the timeline has them. `left_out` names up to ten pictures that did not fit, such as `frame f03` or `before request 1 (frames/a1.before.png)`, and `more_left_out` counts the rest. The agent can raise the budget, ask for a key frame with `get_frame`, or read a request's picture as the resource `showtell://recordings/{id}/{file}`. A recording id with `@moment` is a usage error: the brief is the whole recording.

`wait_for_recording` takes the newest recording that finished after `after`, as `showtell latest --wait --after` does, and answers with its brief. With no `after`, a recording that was ready when the call began does not count. Other recordings that finished with it are named after the brief. The server answers one request at a time, so a wait holds the connection until it ends. `timeout_ms` is 30 s unless given, and at most ten minutes. A client that gives up sooner should pass a smaller `timeout_ms`, and call again with the `after` from the answer.

**Results.** A tool answers with the JSON its command prints for `--json`, as text, and then with remarks such as "showing 20 of 45". It sends no `structuredContent`, because a client that finds it may give the model only that and drop the pictures. A wrong argument, an unknown recording or a missing frame is a result with `isError`, which the model can read and correct. Only an unknown tool or a malformed request is a protocol error.

A `t_ms` that falls between key frames returns the nearest key frame. When no key frame is within 2 s, the tool extracts the exact frame from `video.mp4` into the bundle's `.cache/`. The exact frame is the last picture shown by that time, also in a video that has a picture only when the screen changed. An import of such a video is encoded at a constant rate. Search scans the transcripts in order. If a library grows big enough for a scan to take over a second, the next step is an index in `~/.cache/showtell/`.

Resources expose bundle files as `showtell://recordings/{id}/{file}`, for `manifest.json`, `README.md`, `transcript.json`, `captions.vtt`, `contact-sheet.png` and `frames/{frame}.png`. `resources/list` returns the `README.md` of the newest 50 recordings, and the template `showtell://recordings/{id}/{+file}` covers every other file and recording. Only files the manifest names can be read. Video and audio never go over MCP. Tools return their paths.

**Bundles from other people.** A bundle is refused as a whole, by the server, by every command and by the app, when its manifest names a file outside the bundle, or when anything in its folder is a link that leads out of it. Otherwise a frame or README that links to a private file would be shown to the agent, and `attach` would overwrite what a link points to. The bundle's own folder may be a link. The app leaves a refused bundle out of its library, and gives the Review page only files of the recording it has open. ffmpeg reads a bundle's video only as an MP4 and its pictures only as PNGs, because a playlist under such a name would make it read other media on the disk. For the same reason an imported video has to be in a format that holds its own media: MP4, MOV, Matroska, WebM, AVI, MPEG, FLV, Ogg, ASF or GIF.

When a bundle is added, changed or deleted, the server sends `notifications/resources/list_changed`. A 2026-07-28 client asks for it with `subscriptions/listen`, as Claude Code does, and an older one gets it after its handshake. The server looks at the library folder once a second, and only while a client is listening.

### CLI

The CLI and the MCP server call the same `Library` query module, so `--json` output and tool results have the same shape. Times accept `m:ss`, `h:mm:ss` or milliseconds, with up to three decimals on the seconds, or a number with a unit such as `5s`. Exit codes are 0 for success, 1 for not found, 2 for bad usage and 3 for an invalid bundle. An empty list is a success. A search with no match is not found. `check` adds 4 for an area that did not change and 5 for one that cannot be checked.

Every path a command prints is absolute. For a whole recording, `show` and `latest` print the frames folder once as an absolute path, and then only the file name of each frame. Text output is for an agent's context, so it is short, and `--json` has the rest.

`<id>` is `latest`, a manifest id or a unique start of one, a folder name, or a path. `<id>@<moment>` names one moment in a recording. The moment is a time, or the id of a drawing, mark or key frame: `latest@0:09.6`, `latest@a1`, `latest@f03`. `search` and `marks` print this form, and `show`, `transcript`, `marks` and `frames` take it. Printed times keep their milliseconds, so they read back exactly.

A newer recording than the one `latest` gives may exist that cannot be read, such as one written by a newer showtell. It is then named on stderr, or in a last piece of text from the MCP server, so an older recording never passes for the newest. Its own id gives exit code 3. `latest --wait` ends with that code when the recording it waited for cannot be read.

| Command | Does |
|---|---|
| `showtell list [--mode M] [--since 7d] [--limit N] [--json]` | Lists recordings, newest first |
| `showtell latest [--mode M] [--json \| --path] [--wait [--timeout 10m]] [--after <id>\|none]` | Shows the newest recording as `show` does, or prints only its path. `--wait` blocks until a recording that was not ready at the start is, whenever it was made. If more than one is, it shows the newest and names the others on stderr. At the timeout it exits 1 with the `--after` command that resumes the wait without missing one. `--after` takes only recordings that finished after that one, or any with `--after none` |
| `showtell show <id>[@<moment>] [--json]` | Prints what the recording lacks first, as `No mic audio: ...` or `No transcript: ...` lines, when it lacks something. Then it prints the [drawing requests](#drawing-requests) when the recording has their pictures, and then speech and key frames as one timeline. Without them it prints speech, drawings and key frames as one timeline, or the manifest with absolute paths and the folder as `path` with `--json`. A frame line has the time, the file name, and the ids of its drawings and marks or else its reason, as in `0:11.2 frame f02.png m1`. Over 1,500 words, only speech with a drawing, mark or frame is shown. With a moment, prints its frame with its full path, the drawings and the words within 4 s. It does not print README.md, because that file's paths are relative, and its table puts everything drawn during one long sentence in a single row |
| `showtell transcript <id>[@<moment>] [--from T] [--to T] [--speaker S] [--format text\|json\|vtt\|srt] [--json]` | Prints a transcript slice, cut at words. JSON has segments, and the path of `transcript.json` for word times, which an imported transcript may not have |
| `showtell marks <id>[@<moment>] [--kind K] [--json]` | Lists annotations and marks, each with the words around it, the key frame that shows it, and its close-up and before picture when the recording has them |
| `showtell frames <id>[@<moment>] [--near T] [--window 5s] [--exact] [--crop] [--path \| --json]` | Prints frame paths with their times and annotations, or only paths with `--path`. `--near` gives the nearest key frame, or the exact frame when none is within 2 s. `--exact` always extracts. `--window` adds the key frames around the time. `--crop` needs the id of a drawing or mark, and cuts the area around it from `video.mp4` at full resolution into `.cache/` |
| `showtell search <query> [--speaker S] [--limit N] [--json]` | Searches every transcript for a word or phrase, ignoring case and punctuation |
| `showtell check <id>@<mark> [--out DIR] [--json]` | Takes a fresh still of the display or window that the recording captured, and compares the area of the mark's request with the recording. Exits 0 when it changed, 4 when it did not and 5 when it cannot be checked. See [Checking a fix](#checking-a-fix) |
| `showtell export <id> --markdown [--out DIR] [--json]` | Writes `issue.md` for a GitHub issue or pull request comment: what the recording lacks (`No mic audio: ...`, `No transcript: ...`) when it lacks something, then the [repro steps](#repro-steps) under `### Steps to reproduce` when it has any, then a numbered block for each [drawing request](#drawing-requests), with what was drawn, the words said around it and one picture, the close-up or else the whole frame. The pictures are copied beside it as `request-1.png` and so on, with relative links. `DIR` is `<recording folder>-issue` in the current folder unless given. A recording made before request pictures were kept has a request for each drawing group, with its frame. Nothing is uploaded |
| `showtell export <id> --gh-issue [--out FILE \| -] [--json]` | Writes the same body to `FILE` (`<recording folder>-issue.md` unless given), or to stdout with `-`, with a hidden line where each picture goes (`<!-- Request 1: drag a1.crop.png here, ... -->`) in place of a link. Prints the `gh issue create --title ... --body-file ...` command that would post it, and the pictures to drag into the issue, because `gh` cannot upload them. It never runs `gh`. With `-`, the body alone goes to stdout and the rest to stderr. `--json` prints `{id, title, path, requests, pictures, command, body}` |
| `showtell watch [--json]` | Streams one line per event (`bundle_ready`, `processing_failed`, `bundle_removed`) until interrupted |
| `showtell integrate <app> [--dry-run] [--remove] [--plugin]` | Runs one app's installer: `claude-code`, `codex`, `cursor`, `gemini`, `windsurf` or `vscode`. `--plugin` is for Claude Code and Codex. Still to build: `--project <dir>` and `showtell integrate --list`, which shows the status of every app |
| `showtell models list [--json]`, `use <id>`, `add <path-or-url> --label NAME [...]`, `remove <id>` | Chooses the speech model, or adds one of the user's own and removes it. See [Speech models](#speech-models) |
| `showtell mcp` | Runs the MCP server on stdio |

**The area a crop covers.** A box, spotlight or pen stroke gives its `bbox` and a margin of a twentieth of the video's longer side, 64 px of 1280. An arrow gives the same joined with a square around its tip, because what it points at is past the tip. A mark gives the square around its `at`, an eighth of the longer side in each direction. The area is cut off at the edge of the picture. A mark without `at` has nothing to crop, and says so. The frame is the one where [the drawing is finished](#the-picture-of-a-drawing), or the one at a mark's `t`, so later drawings are not in it.

These commands sit beside the existing `record`, `import`, `attach`, `validate`, and the control commands `toggle`, `draw`, `pause`, `mark`, `overlay` and `panel`. Here is a `watch --json` line:

```json
{"event": "bundle_ready", "id": "01JFB6Q7Z8K3M2N4P5R6S7T8V9", "title": "Checkout sync with Priya and Sam", "mode": "meeting", "path": "/home/box/Recordings/showtell/2026-12-16_2231_checkout-sync.showtell", "at": "2026-12-16T12:58:40Z"}
```

`watch` gets bundle events from a filesystem watch on the library root. It gets failures from the running app over its local socket.

### Checking a fix

`showtell check <id>@<mark>` tells an agent whether its change reached the part of the screen the user drew on, before it reports back. `<mark>` is the id of a drawing or a mark. A time or a key frame is a usage error.

**What it compares.** All three pictures are in the video's pixels.

- The area is the one the request's close-up shows: the frame's `crop` (`frames/a1.crop.png`), or for a recording without request pictures the union of [the areas a crop covers](#cli) of the request's drawings and marks. Every drawing and mark of one request checks the same area.
- Before is the screen 250 ms before the request's first stroke began, or before the mark was set, without the request's drawings. It is `frames/a1.before.png`, or the same moment taken from the video with ffmpeg into the output folder when the bundle has no such file, as for a mark.
- Now is a still of the same display or window, taken by the live preview's capture code at exactly the video's size and without the mouse pointer. On X11 the X server shrinks the display's or window's area of the screen. On macOS `showtell-sck still --no-cursor` asks ScreenCaptureKit for the display or window. A window is found by its id while the same app has it, or else as the only window of that app with the same title, as after the app restarted. A window that moved is checked where it is now, because a window's still is relative to the window.

**How.** The pictures are compared in blocks of 2x2 pixels, by brightness and by the two colour differences, as video stores them. A block changed when one of the three differs by more than 32 of 255. Compression and scaling changed a block by at most 24, measured on the six design mockups recorded as showtell records X11 (H.264 at CRF 23) at 1280x800 and 1920x1080 without scaling, and from 2560x1600 down to 1920x1200 and to 1280x800, against stills from the X server. Single pixels at the edges of text differed by up to 63, which is why blocks are compared. The area changed when 16 or more of its pixels changed, which is less than one letter. A change in shade of 32 or less is not seen, and a line one pixel thin is seen only when it differs by more than 64 from what is behind it.

The recording shows the mouse pointer, and before a drawing it is usually near what is drawn. A spot of change no larger than 48x48 pixels is left out when the recording's second look, 1 s earlier, shows that spot as it is now: something was passing there. A one-letter fix stays a change, because the earlier look has the old letter too. Without ffmpeg there is no second look, and a pointer counts as a change. Pixels that a drawing covers in the video at that moment are not compared. X11 records the drawings, so earlier requests of the same draw session can be on the before picture. When drawings leave less than half of the area, it cannot be checked.

**What it writes.** Three PNGs go to `--out`, or to a new folder in the system's temporary folder, and never into the bundle, which stays as it was recorded: `a1-before.png`, `a1-now.png` and `a1-check.png`, which has before, now and the changes side by side. The changes are drawn on a faded copy of now: changed pixels red, a passing pointer amber, and pixels drawings covered grey. The text answer starts with `changed`, `unchanged` or `cannot check`, then names the area and the paths:

```
changed: 4800 of the 29232 pixels around a1 (16.4%) differ from the recording, within 120x40 at (1120, 16)
Compared 232x126 at (1048, 0) with display "screen" now, and the recording at 0:04.95
Before | now | changes in red: $TMPDIR/showtell-check-…/a1-check.png
Now: $TMPDIR/showtell-check-…/a1-now.png
```

`--json` prints one object:

```json
{"result": "changed", "recording": "01JFB…", "mark": "a1", "area": [1048, 0, 232, 126], "pixels": 29232, "changed_pixels": 4800,
 "changed_share": 0.1642, "min_changed": 16, "changes": [1120, 16, 120, 40], "passing_pixels": 0, "covered_pixels": 0, "before_ms": 4950,
 "source": {"kind": "display", "name": "screen", "id": "screen"}, "before": "$TMPDIR/showtell-check-…/a1-before.png",
 "now": "$TMPDIR/showtell-check-…/a1-now.png", "picture": "$TMPDIR/showtell-check-…/a1-check.png"}
```

`unchanged` has the same fields. `cannot_check` has `recording`, `mark`, `reason` and `message`, which says what to do:

| `reason` | When |
|---|---|
| `no_place` | The mark was set from the keyboard, so it has no place on the screen |
| `no_source` | The recording is an imported video, or does not say which display or window it captured |
| `window_closed` | No window has the id with the same app, or the app and title |
| `window_minimised` | The window is there but not shown. ScreenCaptureKit lists only windows on screen, so on macOS a minimised window is `window_closed`, and the message says it may be minimised |
| `window_covered` | On X11, another window lies over the area of the recorded window. ScreenCaptureKit captures a window under others |
| `display_gone` | The monitor is not connected. The message names those that are |
| `size_changed` | The display or window is not the size in pixels it was recorded at, so the area cannot be found on it |
| `no_display` | There is no X display to read (`DISPLAY` unset or not reachable), or the system has no capture yet (Windows) |
| `no_permission` | The X server refused this process, or macOS Screen Recording is off for the app that runs `showtell`, such as the terminal or the agent |
| `no_picture` | Drawings cover more than half of the area in the recording's picture of it |
| `capture_failed` | The still could not be taken for another reason, which the message gives |

A recording or mark that is not there, a bundle whose before picture is not the video's size, and a video larger than the source it recorded give the usual exit codes 1, 2 and 3.

A display's still shows whatever is on top, as the recording did. If the agent's terminal now lies over the area, that is a change, and the picture shows it. The MCP server has no tool for this. It only reads recordings, and a tool that takes stills of the screen would give that power to every client that loads it, so agents run the command.

## Bundle additions for meetings

The bundle stays `showtell.bundle/v1`. Nothing has shipped, so meeting support goes into v1 directly instead of becoming v2.

```
2026-12-16_2231_checkout-sync.showtell/
  manifest.json            written last; its presence means the bundle is complete
  README.md                adds a Who column to the timeline
  transcript.json          speakers and tracks added
  captions.vtt             new: <v Name> cues, at most 2 lines of 42 characters
  video.mp4                AAC mix of mic and system audio, plus a mov_text subtitle track
  audio/mic.wav            replaces audio.wav: 16 kHz mono, what the transcriber read
  audio/system.wav         new, Meeting mode only
  imports/zoom-transcript.vtt   new: the attached file, unchanged
  frames/  contact-sheet.png    as in PLAN.md
```

The folder is named after the minute the recording started and its title. When another recording already has that name, the new folder ends in `-2`, then `-3` and so on, as in `2026-12-16_2231_checkout-sync-2.showtell`. No recording or import ever writes into another one's folder, even when two are processed at the same time. Processing a kept capture again, with Retry or `showtell process`, replaces the bundle that capture made before. Until `manifest.json` is there, the hidden file `.recording-id` says which recording a folder is for. An import that fails takes its folder away again, because importing once more starts a new one.

These fields are new in `manifest.json`:

```json
{
	"mode": "meeting",
	"video": { "file": "video.mp4", "width": 1920, "height": 1200, "fps": 30, "overlay": "burned", "subtitles": "mov_text" },
	"audio": { "tracks": [
		{ "id": "mic", "file": "audio/mic.wav", "device": "USB Audio", "sample_rate": 16000, "channels": 1,
			"missing": "the microphone \"USB Audio\" is not connected, from 4:10 to 6:02" },
		{ "id": "system", "file": "audio/system.wav", "device": "speakers.monitor", "sample_rate": 16000, "channels": 1 }
	] },
	"transcript": { "file": "transcript.json", "language": "und", "granularity": "word", "error": "load parakeet-tdt-0.6b-v2.gguf: No such file or directory" },
	"captions": "captions.vtt",
	"imports": [ { "file": "imports/zoom-transcript.vtt", "format": "vtt-zoom", "offset_ms": 1800, "matched_words": 2875, "confidence": "high" } ],
	"pauses": [ { "t": 600000, "duration_ms": 45000 } ],
	"annotations": [ { "id": "m1", "kind": "mark", "t": 1392000, "label": "login overlap", "at": [1312, 120] } ],
	"frames": [ { "id": "f07", "t": 1392000, "reason": "mark", "annotations": ["m1"], "file": "frames/f07.png", "words": [4146, 4160] } ],
	"screenshot_cadence": { "name": "balanced", "interval_ms": 500, "changes_found": 34 }
}
```

`audio.tracks[].missing` says why the device was not recorded, and where when that is not the whole recording; the file is silence there. `transcript.error` says why transcription failed, and `transcript.json` then has no words. Both are absent when nothing went wrong, and `README.md`, `showtell show` and MCP `get_brief` say them as `No mic audio: ...` and `No transcript: ...` lines under the header. `mode` is `walkthrough`, `meeting` or `import`. `video.overlay` replaces PLAN's `video.ink` and covers every showtell window on screen. Its value is `excluded` or `burned`. `mark` joins `ink`, `box`, `arrow` and `spotlight` as an annotation kind. Its `at` field is set only when the mark was placed with the pointer. `mark` is also a new key-frame reason. [Screenshot cadence](#screenshot-cadence) explains `screenshot_cadence` and the `scene_change` reason.

`transcript.json` adds `speakers`, `tracks`, and `track` and `speaker` on segments and words:

```json
{
	"schema": "showtell.transcript/v1",
	"language": "en",
	"granularity": "word",
	"speakers": [
		{ "id": "you", "label": "You", "source": "mic" },
		{ "id": "priya", "label": "Priya", "source": "import" },
		{ "id": "sam", "label": "Sam", "source": "import" },
		{ "id": "call", "label": "Call", "source": "system" }
	],
	"tracks": [
		{ "id": "mic", "origin": "on_device", "audio": "audio/mic.wav", "engine": "transcribe.cpp 0.6.0", "model": "parakeet-tdt-0.6b-v2" },
		{ "id": "system", "origin": "on_device", "audio": "audio/system.wav", "engine": "transcribe.cpp 0.6.0", "model": "parakeet-tdt-0.6b-v2" },
		{ "id": "import", "origin": "import", "file": "imports/zoom-transcript.vtt", "used_for": "speakers" }
	],
	"segments": [
		{ "start_ms": 1382040, "end_ms": 1386900, "track": "system", "speaker": "priya",
			"text": "So on anything under 768 pixels the login button slides under the search field.", "words": [4120, 4134] },
		{ "start_ms": 1389100, "end_ms": 1391800, "track": "mic", "speaker": "you",
			"text": "Right, I see it. Let me mark that for the agent.", "words": [4135, 4145] }
	],
	"words": [ { "start_ms": 1382040, "end_ms": 1382190, "text": "So", "confidence": 0.93, "track": "system", "speaker": "priya" } ]
}
```

`model` is the id of the model that transcribed the track: the one the user chose (`parakeet-tdt-0.6b-v2` unless they chose another), the id of a model they added, or, when `SHOWTELL_MODEL` is set, the catalog id whose file name that path has, else the file's name without its extension. `used_for` is `speakers` when on-device words exist for that audio. It is `text` when the import is the only transcript.

## Drawing requests

Each drawing group is a request: what was drawn, the words said around it, and the pictures that show it. A group is the annotations that the key frame for them shows, which are drawings and marks within 3 s of each other (see [The picture of a drawing](#the-picture-of-a-drawing)). The bundle holds the pieces, and `README.md` and `showtell show` put them together. The manifest changes are additive, so a v1 reader that ignores unknown fields still reads every bundle.

A frame that has annotations gains these fields, and a frame without any is as before:

```json
{ "id": "f02", "t": 5750, "reason": "annotation", "annotations": ["a1"], "file": "frames/f02.png",
	"crop": [1048, 0, 232, 126], "crop_file": "frames/a1.crop.png", "before_file": "frames/a1.before.png",
	"also": ["start"], "words": [4, 19] }
```

- `crop_file` is `crop` cut out of `file`, at full size. `crop` is `[x, y, w, h]` in the video's pixels, the union of the areas [`showtell frames --crop`](#cli) gives for each annotation of the frame. It is absent when none of them has a place on screen, as with a mark set from the keyboard.
- `before_file` is the screen 250 ms before the first stroke of the group began, taken from the video before showtell drew on it. It shows the interface without the drawings of this request. On a Linux recording the capture contains the drawings of earlier requests that are still on screen, and the picture has them. A mark is not drawn, so a group of marks has no `before_file`.
- Both files are named for the first annotation of the group and are in `frames/`, which processing again replaces as a whole. A picture that cannot be made is left out and a warning is printed. The recording is kept.
- `also` lists the other reasons the frame was kept for. The start and end frames that show the same screen as a frame with a drawing or mark are not kept again, because the agent would read the same picture twice. Two probes of the screen are the same when no more than three cells of the scene grid differ, which allows for a pointer or a text caret. Frames with drawings are never merged with each other.

`README.md` gets a `## Requests` section when any frame has `crop_file` or `before_file`. Each request is a block:

```
### Request 1, 0:05 (5900 ms)
Drew: box a1 at (1112, 10), 136x52
Said: 0:02 You: "Look at the top right corner of the header. The login button"
Look at: close-up frames/a1.crop.png (232x126 at (1048, 0) of the frame); before it was drawn frames/a1.before.png; frame frames/f02.png
```

`Said` quotes what was said from 2 s before the first stroke began to 2 s after the last was finished, cut at word boundaries. The `## Timeline` table that follows names the drawings by kind and id, and has no `## Marks` list. A recording without request pictures has the table with its full descriptions as before. `showtell show <id>` prints the same blocks with absolute paths, then the speech and the frames that no request shows. `showtell marks` adds `close-up:` and `before:` lines, and `--json` the `crop` and `before` paths. `showtell export` writes the requests as Markdown for a GitHub issue, with one picture each (see [CLI](#cli)).

The header of `README.md` has the capture's app and window title when the manifest's `source` has them (`Captured: Firefox, window "Login"`), and the transcript's language and model (`Transcript language: de (parakeet-tdt-0.6b-v3)`).

### Transcript language

`transcript.json` and the manifest's `transcript.language` hold one code, the language the model reported for the words it transcribed, in lower case (`de`, `en`). With several tracks, it is the language of the track with the most words. A model that reports none gives `en` when the model is English only and `und` (undetermined) when it speaks several. An import gives the language its file declares, which is the `Language:` header of a WebVTT file or the `language` of a showtell `transcript.json`, and otherwise `und`. A recording transcribed by an English-only model records `en` as before.

## Repro steps

A bug such as "click Save, then the modal flickers" is more than pixels. While recording, showtell notes which app is in front with which window title, and each mouse button pressed with where it went, so the agent can follow the user's steps instead of guessing them from frames. The **Clicks and apps** switch turns this off.

**Keys are never recorded.** showtell asks only for mouse buttons going down: on X11 an XInput2 selection of raw button presses on the root window, on macOS a listen-only event tap for left, right and other mouse-down events. There is no step for a key, and a test fails if the watcher asks for key events or anything it stores holds typed text. Typed passwords and tokens stay out of every bundle.

**How it is watched.** On Linux the app's X connection reads raw button presses through XInput2 and asks where the pointer is and which window is under it. Four times a second it reads `_NET_ACTIVE_WINDOW`, or the window with the keyboard when no window manager sets it, with its `WM_CLASS` and `_NET_WM_NAME`. On macOS `showtell-sck watch` reports the frontmost app from `NSWorkspace`, its front window's title, and each press with the window under it, and for a window capture, where the window is when it moves. The event tap may need Input Monitoring. When macOS refuses it, the recording goes on without clicks and the bundle says why. Windows of showtell itself, such as the capsule, the panel and the draw surface, are never steps: a click on one is left out, and while one is in front, the app before it still counts. An app is in front once it has been there for two looks in a row. Wheel turns are not clicks.

Everything seen is written a line at a time to `steps.jsonl` in the capture's work folder, so a capture kept after a crash still has it. Processing maps each click from screen coordinates to the video's pixels for the recorded monitor or window, and leaves out clicks outside it and clicks during a pause. An app that came to the front during a pause is in front from the resume on.

**What the bundle holds.** `steps` in `manifest.json`, in time order, absent when there are none:

```json
"steps": [
	{ "kind": "focus", "t": 0, "app": "Firefox", "title": "Login · Acme" },
	{ "kind": "click", "t": 7120, "button": "left", "at": [1180, 36], "app": "Firefox", "title": "Login · Acme" }
],
"steps_note": "Clicks are not recorded, because macOS does not let showtell watch the mouse. Turn on showtell in System Settings > Privacy & Security > Input Monitoring, then restart showtell."
```

`button` is `left`, `middle`, `right`, `back` or `forward`. `at` is in video pixels, like every other position in the bundle. A click's `app` and `title` are of the window it landed on, which can differ from the app in front just before. `steps_note` says why some steps are missing, and is absent otherwise. `source.scale` is the display's screen pixels per point (2 on a Retina display, 1 on X11). A position in the video times `source.width_px / video.width`, divided by `source.scale`, is in CSS pixels at a page zoom of 100%. The changes are additive, so the bundle stays `showtell.bundle/v1` and a reader that ignores unknown fields reads it as before.

`README.md` gets a `## Steps` section after the requests, one line a step: `- 0:07 (7120 ms) clicked (1180, 36) in Firefox, "Login · Acme"` and `- 0:12 (12000 ms) in front: Terminal, "zsh"`. Clicks of one button within 500 ms and 4 px of each other are one line, `double-clicked` or `clicked (x, y) 3 times`. `showtell show` and the brief of `get_brief` put the same lines in their timeline, in time order with the speech, so the budget cuts them like any other line. `showtell export` lists them under `### Steps to reproduce`, before the requests.

## Default shortcuts

Every default global shortcut is one chord plus one key. The **Shortcuts** button in the control panel's header changes them. Each needs Ctrl, Alt or Super (⌃ or ⌘ on macOS), or is a function key, and no two actions share one. A change applies at once. If the OS refuses a changed shortcut, the editor names it and the old set stays registered. The choices are saved under `shortcuts` in `settings.json`.

| Action | macOS | Windows | Linux |
|---|---|---|---|
| Start or stop recording | ⌥⇧Space | Ctrl+Alt+Shift+Space | Ctrl+Alt+Shift+Space |
| Toggle draw mode | ⌥⇧D | Ctrl+Alt+Shift+D | Ctrl+Alt+Shift+D |
| Pause or resume | ⌥⇧P | Ctrl+Alt+Shift+P | Ctrl+Alt+Shift+P |
| Mark this moment | ⌥⇧M | Ctrl+Alt+Shift+M | Ctrl+Alt+Shift+M |
| Show or hide the transcript overlay | ⌥⇧T | Ctrl+Alt+Shift+T | Ctrl+Alt+Shift+T |
| Show the control panel (launch) | ⌥⇧A | Ctrl+Alt+Shift+A | Ctrl+Alt+Shift+A |

These defaults rest on what each OS and its common apps already use:

- Start and stop avoid the letter R, because the OS recorders already own it. Windows uses Win+Shift+R for the Snipping Tool and Win+Alt+R for Game Bar. GNOME uses Ctrl+Alt+Shift+R for its screencast. KDE Spectacle uses Meta+R, Meta+Shift+R and Meta+Alt+R. Space is the biggest key, which helps when you press it blind during a call.
- On macOS, ⌘⇧ collides with app shortcuts and the ⌘⇧3, 4 and 5 screenshot keys. ⌃⌥ is the VoiceOver modifier. ⌥⇧ shadows only rarely typed characters such as Å.
- On Windows and Linux, Ctrl+Shift collides with app shortcuts such as Ctrl+Shift+T and Ctrl+Shift+P. On many European Windows layouts, Ctrl+Alt is AltGr, so Ctrl+Alt plus a letter types a character.

Registration depends on the OS. macOS uses `RegisterEventHotKey`, which needs no Input Monitoring permission. Windows uses `RegisterHotKey`. Linux on X11 uses `XGrabKey`. KDE and GNOME 48+ use the GlobalShortcuts portal, where the desktop asks the user to confirm. Other desktops bind a key to the CLI (`showtell toggle`, `draw`, `pause`, `mark`, `overlay` or `panel`), which talks to the running app over a local socket. If a shortcut fails to register, the panel says which one and offers to change it.

A global shortcut only works while showtell runs. To make the A chord launch the app from cold, onboarding turns on the macOS login item or Windows start at sign-in. On Linux it installs an autostart entry and, where there is no portal, a desktop keybinding that runs `showtell panel`.

## Visual design system

`app/ui/system.css` holds the tokens and shared components, and `design/refs/b2-side-rail.png` is the reference for the main window. The mockups in `design/mockups` predate this look. App windows are warm cream paper with a faint grain. Things that float over the user's screen stay dark. There is one accent, coral red: the chosen card, switches that are on, the Start button and the record dot.

| Token | Value | Use |
|---|---|---|
| `paper` | `#F8F5EB` | Window background, under a faint SVG grain |
| `paper-2` | `#EEEADD` | Inset wells such as the preview, with a dot grid |
| `paper-3` | `#EAE6DA` | Segmented control tracks |
| `card` | `#FCFAF2` | Cards, buttons and the rail |
| `rule` | `#D1CBBD` | Card borders and dividers |
| `ink` | `#25221C` | Text, and the pressed Resolution segment |
| `ink-2` | `#1A1C1F` | Title bars of the dark floating windows |
| `graphite`, `muted` | `#686357`, `#8E8A7E` | Secondary and disabled text |
| `rec` | `#CE381B` | The accent |
| `rec-ink`, `rec-soft` | `#B83017`, `#FFF2E8` | Accent text and the chosen card's fill on paper |
| `rec-hi` | `#FF9480` | Accent text on dark floating windows |
| `mint-ink` | `#24644D` | "On device" and the live preview badge |
| `mint` | `#52EEBF` | Live and on, on dark surfaces |
| `ink-coral`, `ink-amber`, `ink-cyan` | `#FF514D`, `#FFC53D`, `#22B8F0` | Drawing ink colours. Amber also marks Paused |
| `spk-you` | `#0A8A66` | The YOU speaker |
| `magenta`, `pink`, `violet`, `sky` | `#E5489A`, `#F287BF`, `#9A7BEA`, `#5EB4E6` | Dither art, and speaker colours for named speakers |

**Type.** Every window sets its text in Geist. Size, weight and colour do the work that different typefaces would. The font files are in `app/ui/fonts` with their licence, so nothing loads from the network.

- Headings are weight 600 at -0.02 to -0.03em: the source title (27 px), rail and drawer headings (19 px), the recording and processing headlines (36 px) and the review title (33 px).
- Controls and names are 12 to 16 px at weights 500 to 600. Details such as sizes, the summary and paths are 11 to 14 px at weight 400, in `graphite`.
- Digits have one width (`tabular-nums`) everywhere but in headings, so timers, timecodes and sizes line up and do not move as they change. The timer is the largest text on the recording screen (64 px at weight 500).
- Uppercase labels, such as speakers and timeline lanes, are weight 600 at 0.05 to 0.07em.
- Geist Mono is only for the prompt the user copies for an agent: the prompt in Review's dark panel. `scripts/check-panel.mjs` fails when any other text uses it.
- Both faces come from the `geist` npm package 1.10.0, under the SIL Open Font License.
- The report uses Geist 600 at -0.045em tracking for its large headlines, which is the Jev headline treatment.

**Chrome.** The main window has no dark title bar. A 56 px cream header carries the logo and wordmark on the left, then "On device", the Library button and the window controls on the right; on macOS the traffic lights sit on the left and Library is the rightmost item. Cards have a 12 px radius, a 1 px `rule` border and a soft shadow. Retro dialogs are cream cards with a light 34 px title bar. The agent hand-off keeps Treg's dark terminal panel. The capsule, the live transcript and the draw toolbar stay near-black at 94% opacity with a 14 px radius.

**Motifs.**

- The paper grain on every app window, and the dot grid in the preview well.
- Line icons on a 24 px grid on the setup screen, header and drawer (`app/ui/icons.js`); 12x12 pixel icons remain in the floating windows, the recording screen and the review.
- Ordered-dither clouds (4x4 Bayer, 3 px pixels, a nine-colour palette) in thumbnails and report headers.
- Pixel level meters made of 4x10 px segments in the capsule.
- The app mark is the One stroke tile from `assets/logo/logo.svg`: a mint line that circles a coral record dot and ends in a speech-bubble tail.

There are no fabric, textile, woven or stitched textures. The only motion in v1 is the record dot blinking at 1 Hz and draft words fading in. Body text and labels reach at least 4.5:1, which is why accent text on paper uses `rec-ink` and mint text uses `mint-ink`. `muted` reaches about 3.2:1 on paper and is kept for disabled controls and small secondary marks such as timestamps.

## First reviewable build (16 to 17 Dec)

The target is Linux X11. macOS stays first for the signed MVP in PLAN.md. Every milestone ends with a check. `BUILD-NOTES.md` records the result of each check and anything that blocked one.

**Test desktop.** Debian 13, 8 cores, 15 GB RAM. The desktop is Xvfb `:12` at 1920x1200 under xfwm4 with the compositor off. Audio is PulseAudio with a null sink `speakers`, its monitor `speakers.monitor`, and a null source `mic`. It has ffmpeg 7.1 (with `x11grab` and `pulse`), Rust 1.85.1 and Node 24. The build packages are listed under [Run and test it on Linux X11](#run-and-test-it-on-linux-x11).

**Layout.**

- `crates/showtell-core` holds the types, schema, validator, importers, alignment, README and captions writers, and the recorder state machine.
- `crates/showtell-cli` builds the `showtell` binary.
- `app/` is the Tauri 2 shell, with vanilla TypeScript and the CSS from `design/mockups/src/system.css`.
- `fixtures/` holds the test data.
- `scripts/` holds the run and test scripts.

**First-build shortcuts, each marked in code as temporary.**

- Capture goes through an ffmpeg subprocess behind the `Capture` trait. It uses `x11grab` for the screen and `pulse` for the mic and `speakers.monitor`. Native PipeWire capture replaces it in PLAN.md's M5.
- Every window is an opaque Tauri window. Without a compositor, draw mode is freeze-and-mark. The ffmpeg subprocess does not hand out frames, so freeze-and-mark takes its still with a one-frame X11 grab (`XGetImage`, or `ffmpeg -f x11grab -frames:v 1`).
- `scripts/run-linux.sh` exports `WEBKIT_DISABLE_DMABUF_RENDERER=1`. WebKitGTK's DMA-BUF renderer is a known cause of blank Tauri windows on machines without a GPU, such as this Xvfb desktop. This is a precaution, not something observed here.
- Transcription uses `transcribe-cpp` 0.6.0 on CPU, with Parakeet TDT 0.6B v2 (English only) as the default model. If that crate does not build within 2 hours, the build switches to `whisper-rs` with `ggml-base.en` and writes the real engine into `transcript.json`. The schema does not change. [Speech models](#speech-models) says how the model is chosen.

| # | Milestone | Check |
|---|---|---|
| B1 | Core types, JSON Schema generated from them, `showtell validate`, README writer, two hand-made fixture bundles (walkthrough, meeting) | `cargo test` passes, and `showtell validate` accepts both fixtures |
| B2 | Importers (VTT with Zoom and Teams speakers, SRT, timestamped text), alignment, `captions.vtt`, `showtell import <video> --transcript <file>`, `showtell attach <bundle> <file>` | Golden tests per format. An import of a fixture video makes a bundle that validates. Alignment recovers a known 1.8 s offset within 100 ms |
| B3 | Control panel matching mockups a and d: Idle, Library, Processing and Review against fixture bundles, and Copy for agent | Screenshots of the app on `:12` saved next to the mockup PNGs in `build-review/`. `xclip -o` shows the prompt after Copy |
| B4 | Recording: screen, mic and system audio as separate tracks, Countdown, pause and resume, stop | A 20 s recording while a fixture plays into `speakers` gives a non-silent `system.wav`, and the video duration is within 100 ms of the wall clock minus pauses |
| B5 | Final transcription, merge and dedupe, key frames, contact sheet, a full bundle shown in Review | Word error rate on the fixture speech is under 15%, and the bundle validates |
| B6 | Draw mode: freeze-and-mark here, a transparent overlay when a compositor runs, all tools, colours, undo, clear and marks | An `xdotool` script draws a box at known coordinates, and the manifest's `bbox` is within 2 px |
| B7 | Meeting mode: live pass, transcript overlay, capsule meters, the "No call audio" warning | With the fixture call playing, overlay lines appear. The measured latency from speech to committed word is logged |
| B8 | Global shortcuts with `XGrabKey`, and the CLI control commands over a local socket | `xdotool key ctrl+alt+shift+space` starts and then stops a recording |
| B9 | `BUILD-NOTES.md`: path, branch, commands, what works, what does not, and the evidence for each check | A reviewer can follow it without reading code |

**Test data and hooks.**

- `fixtures/audio/call-2spk.wav` is about 60 s of two voices, made from LibriSpeech test-clean (CC BY 4.0) or espeak-ng.
- `fixtures/transcripts/` holds the matching Zoom VTT, Teams VTT, SRT and timestamped text, with a known offset.
- `fixtures/audio/narration.wav` is the narration sample.
- `scripts/play-fixture-call.sh` plays the call into `speakers`.
- `SHOWTELL_FAKE_MIC=<wav>` makes the recorder read a file instead of the mic, for a test machine whose mic is a null source.

**Out of the first build.** macOS and Windows capture, overlays and hotkeys (the core and CLI compile there). Native PipeWire capture, layer-shell and Wayland portals. Signing and installers. Diarization, burned-in captions, trim and redaction. Meeting auto-detection. Settings beyond the shortcut and overlay-layout choices.

### Next build increment (B10 to B14)

This increment adds the 17 Dec notification and integration requirements on top of B1 to B9. The CLI commands come first, because the MCP server and the installers reuse them.

| # | Milestone | Check |
|---|---|---|
| B10 | The `Library` query module, and the CLI read commands `list`, `latest`, `show`, `transcript`, `marks`, `frames`, `search` and `export`, each with `--json` | Golden `--json` output on the two fixture bundles. A JSON Schema for each output, generated from the Rust types |
| B11 | `showtell mcp`, with all eight tools and the resources | An MCP client test lists tools, calls each one on the fixtures, and gets a frame back as image content. Claude Code answers "what did I mark at 23:12?" through the server |
| B12 | The integrations registry, `showtell integrate` for every app, the first-run step and Settings › Integrations (mockup f) | Run twice, each installer leaves byte-identical files. `--remove` restores the backup. The Claude Code and Codex installers run here against a scratch `HOME`. Each other app's path is marked confirmed or unconfirmed in `BUILD-NOTES.md` |
| B13 | Notifications on all three OSes, the toast and tray fallback, Settings › Notifications, and `showtell watch` | Here, with `xfce4-notifyd` running, a finished fixture recording shows "Transcript ready" with three actions. Without it, the toast and tray dot appear. A forced transcription failure shows "Processing failed at Transcribe", and Retry produces the bundle |
| B14 | Send to, driven by the registry | `xclip -o` matches the prompt in Review, and the chosen app comes to the front |

### Run and test it on Linux X11

Install the build dependencies once:

```
sudo apt-get update
sudo apt-get install -y build-essential pkg-config cmake clang libclang-dev \
	libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libayatana-appindicator3-dev \
	libxdo-dev libssl-dev xdotool xclip
```

Rust 1.85.1 from Debian meets Tauri 2's minimum of 1.77.2. If a dependency asks for a newer compiler, install rustup stable.

Test the build:

1. Open a terminal on the X11 desktop.
2. Open `BUILD-NOTES.md` in the build's checkout. It names the path and the branch.
3. Run `./scripts/run-linux.sh`. It builds on first run, then opens the control panel on `:12`.
4. **Walkthrough.** Start with the Space chord or the button. Within the first seconds, press the D chord, draw a box and an arrow, and press Esc. Speak if you have a mic, or set `SHOWTELL_FAKE_MIC=fixtures/audio/narration.wav` before step 3. Stop with the Space chord.
5. Check that Review shows the transcript, both marks on the timeline and in the frames, and a key frame with the box.
6. **Meeting.** Pick Meeting, start, and run `./scripts/play-fixture-call.sh` in a second terminal. Expect lines in the overlay within a few seconds. Press the M chord once, then stop.
7. In Review, use Attach transcript… with `fixtures/transcripts/call-2spk.zoom.vtt`. CALL turns into two names, and the header shows the offset.
8. Use Copy for agent, then paste the prompt into the chat of any agent that can run commands. Ask "what did I mark, and when?" Expect the mark's time and the words around it.
9. Run `showtell validate ~/Recordings/showtell/<newest>` and expect it to pass.
10. Run `showtell import fixtures/video/demo.mp4 --transcript fixtures/transcripts/demo.srt` and open the result in Review.

To test the next increment (B10 to B14) here:

1. Install a notification server and the test tool once with `sudo apt-get install -y xfce4-notifyd libnotify-bin`. Check it with `notify-send test`.
2. Run `showtell list --json` and `showtell transcript latest --from 23:00 --to 23:30 --speaker priya`.
3. Run `showtell integrate --list`, then `showtell integrate claude-code --dry-run`. This is a shared machine with real Claude Code and Codex configs, so apply with `HOME=$(mktemp -d)` first, or use `--remove` afterwards.
4. Start `showtell watch --json` in one terminal, finish a recording, and expect a notification and a `bundle_ready` line.
5. In Claude Code with the server installed, ask "list my showtell recordings" and "show the frames near 23:12 in the latest one".

What will look different here than on a normal desktop:

- Draw mode freezes the screen, because xfwm4 runs without a compositor.
- The capsule and overlay appear in the video, because X11 capture records the whole screen.
- A remote desktop viewer such as noVNC may swallow some chords. If a chord does nothing, use the capsule buttons or `showtell toggle`.

### macOS and Windows

The first build only records on Linux. On a Mac or a Windows PC, the CLI (`validate`, `import`, `attach`) and the panel's Review and Import work. Recording waits for PLAN.md's M3 and M6.

| | macOS | Windows |
|---|---|---|
| To build and run what exists | Xcode Command Line Tools, rustup, Node 20+, `brew install ffmpeg` | rustup with MSVC, Visual Studio 2022 Build Tools (C++), Node 20+, ffmpeg on `PATH`. WebView2 ships with Windows 11 |
| For recording later | macOS 15+, Screen Recording and Microphone permission for the app. Use a stable signing identity, because grants are tied to it. Run unsigned builds with `xattr -dr com.apple.quarantine` | Windows 11. The capture border shows in v1. Allow microphone access in Privacy settings. SmartScreen warns on unsigned builds |

## Where this spec changes PLAN.md

- **The first build is Linux X11, not the macOS MVP.** It is reviewed on Linux first. The signed macOS MVP keeps its place in PLAN.md's milestones.
- **System audio and live transcription move into v1.** They were "later". The meeting requirement needs both. Final word times still come from the batch pass after stop, as PLAN.md decided.
- **`audio.wav` becomes `audio/mic.wav` and `audio/system.wav`, and `video.ink` becomes `video.overlay`.** The bundle also gains `mode`, `captions`, `imports`, `pauses`, the `mark` kind and the transcript's `speakers` and `tracks`. All of this lands in v1.
- **The first build captures through an ffmpeg subprocess.** It sits behind the same `Capture` trait, and native backends replace it.
- **MCP and the skill installers move up from "later" to the next increment (B10 to B14).** PLAN.md's handoff of a folder plus Copy for agent stays the baseline. The MCP server and the CLI read the same folders.
- **Notifications and an app choice are new.** PLAN.md had neither.
- **The default model is English-only Parakeet TDT 0.6B v2, and the model can be changed.** PLAN.md chose v3 and asked whether English alone was enough (open question 5). The answer is English by default, with v3 and a small English model in the catalog and the user's own models allowed. See [Speech models](#speech-models).

## Open questions and defaults

Each question has a default, which applies until the question is decided.

1. **Consent reminder.** Default: a one-time reminder on the first Meeting recording, then a setting. Alternative: a reminder on every Meeting recording.
2. **Named speakers without an import.** Default: YOU and CALL only in v1. On-device diarization (for example sherpa-onnx) is a later option.
3. **Live transcript in Walkthrough.** Default: off, and on in Meeting.
4. **Transcript overlay in Linux video.** Linux cannot exclude it from capture. Default: it stays visible and is burned in. Alternative: put it on a second display.
5. **Keeping audio tracks.** Default: keep both WAVs, at about 1.9 MB per minute each.
6. **Start and stop key.** Default: Space with the chord. Alternative: R, which clashes with GNOME on Linux.
7. **Mark labels.** Default: no prompt while recording, and you add labels in Review. Alternative: a small label field after the M chord.
8. **Burned-in caption export.** Default: later. `captions.vtt` and the soft subtitle track cover playback now.
9. **Meeting auto-detect**, such as suggesting Meeting mode when a call app is running. Default: later.
10. **Product name.** `showtell` is still a placeholder.
11. **Platform after Linux.** Default: macOS next, per PLAN.md.
12. **Send to an app.** Default: copy and bring the app to the front, never typing into it. Alternative: open a terminal running the CLI agent in a chosen repo.
13. **ChatGPT desktop.** Default: clipboard only, because local MCP would need a network port. Alternative: an opt-in loopback HTTP server, which breaks "no listener".
14. **MCP write tools**, such as renaming a recording or labelling a mark. Default: none in v1, read-only.
15. **Notifications for imports.** Default: on, the same as recordings, because an import of a long video also takes minutes.
