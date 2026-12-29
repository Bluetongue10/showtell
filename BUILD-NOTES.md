# showtell first build: notes for review

Thursday 17 Dec 2026, updated after the X11 review.

The first Linux X11 build was made on the `build/overnight-linux` branch. Evidence paths under `build-review/` and `reports/` are written by the scripts named below and are not in the repository.

## macOS port, 17 Dec

Branch `build/macos`. Scope: a Mac build that records the display, your voice and call audio, keeps drawings and marks, shows live YOU and CALL text, and ends in a validated bundle in Review, without changing Linux. No Mac was available. GitHub's macOS runners were the only Mac. See README.md, "Run on macOS", for install and a manual checklist.

**How it works.**
- `app/src-tauri/sck/main.swift` builds `showtell-sck`, which ships inside the .app. It feeds ScreenCaptureKit video (scaled to a 1920 px long edge), ScreenCaptureKit system audio and the microphone (AVCaptureSession) to ffmpeg through FIFOs. Video is paced at 30 fps from a start time Rust chooses. Audio is placed by sample position from the Mac host clock, so gaps become silence.
- ffmpeg writes the same segment files as on Linux, so the live pass, pause and resume, and processing are shared. FIFO tracks count from pts 0, and `SegmentFiles.pts_epoch_us` records the wall-clock time of pts 0. X11 keeps 0.
- `CaptureConfig.backend` (`x11` or `screencapturekit`) sets the manifest's capture label, `video.overlay` and source size. ScreenCaptureKit leaves showtell's windows out of the video, so the manifest says `excluded`. Processing then keeps `frames/fNN.clean.png` and draws the ink with `showtell_core::ink` (tiny-skia, mirroring draw.js).
- The draw surface is a transparent window at NSScreenSaverWindowLevel on every Space, beside full-screen apps. Its canvas is sized in video pixels, so pointer points map to video pixels on Retina. The capsule and transcript float one level above. Shortcuts use the Tauri plugin, which calls RegisterEventHotKey, with ⌃⌥⇧.
- The model and settings live in `~/Library/Application Support/showtell`. Recordings stay in `~/Recordings/showtell`, as on Linux. Clipboard is `pbcopy`, reveal is `open`, and the app adds Homebrew to PATH when opened from Finder. transcribe.cpp builds with Metal and falls back to the CPU.
- The panel shows a first-run card when Screen Recording, Microphone or ffmpeg is missing, with buttons that open the right System Settings pane. Info.plist has the usage strings. Entitlements.plist has audio input. The build is ad-hoc signed without hardened runtime.

**Verified in CI only** (macos-15 runner, Apple Silicon, macOS 15.8.3, Homebrew ffmpeg 9.1, Screen Recording and Microphone already granted by the image):
- **Green run.** https://github.com/Bluetongue10/showtell/actions/runs/50056340554 on `0351e5b` passed the macOS and Linux jobs. Its smoke step recorded 14.4 s through ScreenCaptureKit with the fixture narration as the mic and the fixture call playing through the speakers. The bundle validated with 41 YOU words, 23 CALL words and 3 inked frames with clean copies, transcribed with Metal on the runner's paravirtual GPU. The artifact `showtell-macos-arm64` holds `showtell_0.1.0_aarch64.dmg` (7.1 MB) and `showtell-macos-arm64.app.zip`.
- Release build, the workspace tests, a bundled `showtell.app` with `showtell-sck` inside, ad-hoc signature, and `codesign --verify --deep --strict`.
- `showtell validate` on both fixture bundles, and `showtell import` of `fixtures/video/demo.mp4`.
- An earlier 14 s capture by `showtell record --meeting --demo-annotations` (run 50034022682). Video, mic and system tracks started at +0.000 s and spanned 14.43, 14.76 and 14.42 s of 14.45 s. The system track holds the fixture call that `afplay` played on the runner. That run's bundle had silent audio because of a processing bug (below). Reprocessing the same capture here with the fix gave 47 YOU and 23 CALL words, three frames with clean copies and `overlay: excluded`.

**Problems found on the runner and fixed.**
- `macos-14` is rejected ("The configuration 'macos-14-arm64-us-xl' is not supported"). The job uses `macos-15`. See `build-review/macos/runner-probe.txt`.
- Homebrew ffmpeg 9.1's native `aac` encoder spins at 100% CPU on 16 kHz mono input (a `sample` stack showed the `enc0:1:aac` thread busy). It finishes at 48 kHz, and `aac_at` finishes on both. macOS encodes AAC with `aac_at`.
- ffmpeg 9.1 rejects `-thread_queue_size` on inputs (exit 234), and applied `-itsoffset` to the rawvideo input but not to s16le. FIFO tracks therefore count from pts 0, with the epoch stored beside them.
- After that change, processing compared a wall-clock video start with a file-relative audio start and trimmed all audio away. The fix adds the epoch, and `tests/sck_fifo_capture.rs` now asserts audible audio from the start.

**Local checks on Linux** (rerun them with these commands):
- `cargo test --release --workspace`: 32 tests pass and 1 is ignored. `cargo test --release -p showtell-media --test sck_fifo_capture -- --include-ignored` also runs the processing test, which needs the model.
- `tests/fake-sck.py` speaks `showtell-sck`'s contract. It runs the FIFO plumbing, stop order and processing with inked frames under Linux ffmpeg 7.1.
- `scripts/check-e2e.sh walkthrough` and `meeting` on `:12` pass (31 and 33 checks, live median 2251 ms). See `build-review/macos/linux-e2e-*.txt`. A test pins the X11 ffmpeg arguments to their previous value.

**Untested on real hardware.**
- The overlay windows: level above full-screen apps, every Space, focus and Esc in draw mode, and click-through after leaving draw mode.
- Retina mapping of pointer to video pixels (the runner display is 1024×768 at 1x).
- The real microphone through AVCaptureSession (CI used the fixture file), the permission prompts, and the first-run card.
- Global shortcuts, Metal transcription speed, the live pass's latency, and exclusion of the app's own windows. The CLI capture excluded no app because there was no app window.
- Intel Macs. The code builds for x86_64 by design, but no Intel job ran.

## X11 review, 17 Dec

- **Scope.** Record the entire display, voice and drawings during walkthroughs and meetings. Check that another person can replay the recording, inspect each mark and give the bundle to an agent. Evidence is under `build-review/astra/`. The offline comparison is `reports/build.html`.
- **Test setup.** The tests used the release Tauri app on X11 display `:12` with xfwm4 and no compositor. xdotool drove shortcuts and pointer drags, and ffmpeg x11grab captured the screen. The default mic is silent. The voice tests used `fixtures/audio/narration.wav` as the microphone. The call played through PulseAudio with `scripts/play-fixture-call.sh`.
- **Capture.** The Space shortcut started the countdown and stopped recording. Each test paused and resumed once. Video duration matched elapsed time from the first frame minus pauses within the 100 ms limit. Walkthrough recorded 23.168 s (17 ms difference), with 56 mic words. Meeting with narration recorded 33.100 s (13 ms difference), with 53 mic words and 64 CALL words. Meeting with a silent mic recorded 33.249 s (9 ms difference), with 0 mic words and 64 CALL words. After resume, every line on the silent-mic overlay still read CALL. A separate Walkthrough cancelled the countdown with Escape, started again and switched on live YOU captions with Ctrl+Alt+Shift+T.
- **Drawing.** The old full-screen window showed a black background. It now loads the captured PNG through the local media server and maps pointer positions to the image pixels. The test drew a 212×48 box at (400,300), an arrow from (900,700) to (1100,500), a pen stroke from (4,4), a highlighter, a 500×300 spotlight, and a 240 px square ending at the lower right. It cleared and restored them, marked (1300,420), then pressed Escape and added a second mark. Frame 2 shows all six drawings in each bundle. The two mark frames landed at 12436 and 14797 ms in Walkthrough and 11680 and 13954 ms in the narrated Meeting.
- **Audio and live text.** The live pass now decodes each input separately. It uses 3.6 s windows, checks every 750 ms when CPU time permits, and requires two passes to agree. Draft text now appears separately from committed text. This departs from the spec's mixed six-second pass because per-word volume comparisons broke down during overlap. The simulated microphone now delivers silence in real time when the file ends. The raw PCM outputs keep the original start time and advance by sample count.
- **Latency.** Across five stall-free Meeting runs with the revised decoder, the median per run ranged from 1.764 to 2.372 s against the 3 s target. The 90th percentile ranged from 2.929 to 3.414 s. The longest sample took 4.534 s. The five logs contain 377 committed words. Three earlier runs contribute timing data only. The last two used the final build. The log uses the lower middle word for even sample counts. The metric estimates word end to decoder commit from PCM position and inference time. It excludes device buffering and screen paint. The two-pass rule and CPU inference set the delay. During one overlapping run the app used about 3.3 cores and ffmpeg about 0.4 of eight cores. These are fixture results, with no claim about a different CPU.
- **Old outlier.** The original log ends with three large values, 64,614, 63,974 and 63,654 ms. The recording lasted 29.483 s. The latency file appeared 61.546 s after stop. The old decoder counted work that finished after the overlay closed. The new code discards results after stop or a segment change. A stall is consistent with that timing. The evidence cannot identify the cause of the stall. See `outlier.txt`.
- **Control panel.** GTK published a 200 px minimum and maximum when resizing was disabled. Explicit matching size hints now give a 760×64 capsule and 960×120 caption window. Keyboard focus during countdown lets Escape cancel and leaves Escape available for drawing. The transcriber status comes from recorder events. Live and system audio switches control the actual inputs. The Transcript card holds the layout switch. This build has no separate Settings window.
- **Review.** Both recorded videos played with captions, Annotations and Frames were selected, and Copy for agent was used. The clipboard contained the Claude Code prompt and each bundle's absolute README path. See `solo-copy.txt` and `duplex-copy.txt`. Clicking a frame pauses there. Overlapping speech no longer duplicates annotation tags. Timing before a pause stays fixed on resume. The error dialog distinguishes restarting a capture from rerunning saved processing.
- **Visual comparison.** The actual windows were compared to mockups A to E. The Jev and Treg website captures that this was first checked against are not in the repository any more, because they are other people's pages. The app uses the supplied JT-1 artwork, including its recording animation, and the desktop icon set. The header controls, font sizes, meters, tool icons, captions and annotation chips now follow the shared styles. Setup reflows at 960×640. The X11 overlays stay opaque on this desktop. Mockup F describes future integrations.
- **Verification.** All 19 tests passed under `cargo test --release --workspace`. The release build at `0668935` passed all three end-to-end checks on repeat. Each bundle passed `showtell validate` with eight annotations and four frames. The logs and captures are in `solo/`, `duplex/` and `silent/` under the evidence directory. Recordings used temporary libraries under `/tmp/astra/`. Regenerate the offline report with `python3 scripts/make-report.py`. The decision log is `build-review/astra/decisions.tsv`.

## Summary

Walkthrough and Meeting both record the whole 1920×1200 display on this machine. Review plays the resulting video with captions through the local media server. The fixture mic feeds ffmpeg in real time, and processing trims audio by sample count to match the video.

The table below retains earlier fixture and import results. The new release runs supersede the earlier capture, drawing and live transcript results.

## How to run it

From the root of a checkout:

```
./scripts/run-linux.sh
```

The script builds the release binaries on first run, which takes about 2 minutes. It links `showtell` into `~/.local/bin` and copies the two fixture bundles into `~/Recordings/showtell`. Then it opens the panel on `$DISPLAY` (default `:12`). The default Parakeet model (730 MB) downloads into `~/.local/share/showtell/models/` the first time it is needed. Recording and transcription run locally. Bundles stay in `~/Recordings/showtell`.

- `SHOWTELL_FAKE_MIC=fixtures/audio/narration.wav ./scripts/run-linux.sh` uses the narration as the mic, paced in real time. This machine's real mic is a silent null source.
- `./scripts/play-fixture-call.sh` plays the two-voice call into `speakers`, as a meeting app would. Run it in a second terminal for Meeting mode.

### Things to try

1. **Walkthrough.** Press **Ctrl+Alt+Shift+Space**. After the countdown, press **Ctrl+Alt+Shift+D** to draw. B is box, A is arrow, P is pen, H is highlighter, S is spotlight, 1/2/3 pick a colour, Ctrl+Z undoes, C clears, M marks at the pointer, and Esc leaves draw mode. The P chord pauses and resumes, the M chord marks a moment, and the Space chord stops. Processing takes a few seconds, then Review opens.
2. **Meeting.** Pick the Meeting card, start, and run `./scripts/play-fixture-call.sh`. CALL lines appear in the overlay on the right within a few seconds.
3. **Review.** Play the video with captions. Click transcript rows to seek, and use the timeline and tabs. Then use **Copy for agent** and run `xclip -selection clipboard -o`.
4. **CLI**
   - `showtell validate ~/Recordings/showtell/<bundle>`
   - `showtell process ~/Recordings/showtell/.work/<id>` reruns processing on a kept capture.
   - `showtell import fixtures/video/demo.mp4 --transcript fixtures/transcripts/demo.srt`
   - `showtell attach <bundle> fixtures/transcripts/call-2spk.zoom.vtt`
   - `showtell toggle|draw|pause|mark|overlay|panel`
5. **Automated end-to-end check.** Close any running showtell window and quit the app first. Each check launches its own app and writes `build-review/e2e-<mode>-evidence.txt`.
   - `scripts/check-e2e.sh walkthrough`
   - `scripts/check-e2e.sh meeting`
   - `SHOWTELL_FAKE_MIC= scripts/check-e2e.sh meeting`, which plays the call only, with the real silent mic

## Milestones and evidence

| # | Result | Evidence |
|---|---|---|
| B1 Core types, generated schema, validate, README writer, fixture bundles | **Pass** | `cargo test -p showtell-core -p showtell-cli`: 14 passed. `showtell validate` passes `fixtures/bundles/walkthrough.showtell` (5 annotations, 6 frames, 58 words) and `meeting.showtell` (4 annotations, 5 frames, 55 words). A deliberately broken copy exits 1 with 4 errors. See `build-review/b1-b2-evidence.txt` |
| B2 Importers, alignment, captions, import, attach | **Pass, with one caveat** | Golden tests for Zoom VTT, Teams VTT, SRT and timestamped text. Alignment finds +1820 ms for the three cue formats and +1760 ms for timestamped text, against a known +1800 ms. `showtell import fixtures/video/demo.mp4 --transcript fixtures/transcripts/demo.srt` makes a bundle that validates. `showtell attach` with the Zoom VTT names Priya and Sam. The caveat is that alignment adds a fixed 200 ms lead correction (`ONDEVICE_WORD_LEAD_MS`), because Parakeet's word starts run about 220 ms early on this espeak fixture. It is fitted to one synthetic fixture |
| B3 Control panel: Idle, Library, Processing, Review, Copy for agent | **Pass** | See the before and after captures in `build-review/astra/`. The clipboard matched the selected bundle after playback in each mode. |
| B4 Recording: separate tracks, countdown, pause/resume, stop | **Pass** | Walkthrough recorded 23.168 s (17 ms difference), with 56 mic words. Meeting with narration recorded 33.100 s (13 ms difference), with 53 mic words and 64 CALL words. Meeting with a silent mic recorded 33.249 s (9 ms difference), with 0 mic words and 64 CALL words. |
| B5 Final transcription, merge/dedupe, frames, full bundle in Review | **Pass** | Three validated bundles with captions, separate Meeting tracks, marks and a contact sheet. See the release run logs in `build-review/astra/`. |
| B6 Draw mode: freeze-and-mark, tools, colours, undo, clear, marks | **Pass** | The draw surface began at (0,0) and covered 1920×1200. The end-to-end checks verified all six drawing positions, clear times, both marks and the matching frames. |
| B7 Meeting mode: live pass, overlay, meters, "No call audio" | **Median met target** | Across five stall-free Meeting runs with the revised decoder, the median per run ranged from 1.764 to 2.372 s against the 3 s target. The 90th percentile ranged from 2.929 to 3.414 s. The longest sample took 4.534 s. The five logs contain 377 committed words. Three earlier runs contribute timing data only. The last two used the final build. See `duplex/e2e-meeting-active.png` and `silent/e2e-meeting-resume.png` in the review directory. |
| B8 Global shortcuts (XGrabKey) and CLI control over a socket | **Pass** | `xdotool key ctrl+alt+shift+space` started a recording in all three runs, and stopped it in the final run. `showtell panel`, `showtell mark` and `showtell pause` answered `ok` over the socket |
| B9 These notes | **Pass** | This file and the offline report at `reports/build.html`. |

## What does not work, or was not checked

- **Live speech remains provisional.** Some words take over three seconds to commit and some are missing or misheard. Review uses a fresh transcription after stop. The latency JSON files record committed words only.
- **Hardware coverage.** The tests used a file and a silent PulseAudio source. They do not establish microphone quality, acoustic echo behaviour, multi-display mapping or Wayland support.
- **The VM interrupted Walkthrough and Meeting checks.** At 12:28 the kernel reported three `virtio_balloon` failures. The journal watchdog failed at 12:43. More balloon errors accompanied a second interruption during Meeting. See `build-review/astra/interrupted-run.txt`. These runs were excluded and both were repeated. None of the final three logs show clock jumps or frame stalls. A silent-mic check also took 127 s between stop and completion, including a gap in VM activity and a systemd-logind crash. That run and another with a 947 s clock jump were excluded, and the test was repeated. Recording across suspend can leave a long held frame.
- **X11 capture.** The image freezes while drawing. The desktop recording includes visible controls and the transcript overlay. The manifest reports `overlay: burned`.
- **Pending features** include the processing queue, Window and Region capture, the tray item, the consent reminder and shortcut rebinding. Retry runs processing again from `session.json` when a saved capture exists.
- **First build choices** include ffmpeg subprocess capture, opaque floating windows, `WEBKIT_DISABLE_DMABUF_RENDERER=1` and a local media server.
- **Other differences from the spec.** The UI uses JavaScript modules. The recorder state machine lives in `crates/showtell-media/src/recorder.rs`. Alignment includes a 200 ms lead correction fitted to the espeak fixture (B2).

## Layout

- `crates/showtell-core` holds the types, generated schema (`schema/*.json`), validator, importers, alignment, attach, key frames, README and captions writers, and bundle IO.
- `crates/showtell-media` holds ffmpeg capture, transcription (transcribe-cpp), the live pass, the processing pipeline, the media importer and the recorder state machine.
- `crates/showtell-cli` builds the `showtell` binary.
- `app/src-tauri` is the Tauri 2 shell: commands, windows, hotkeys and the socket. `app/ui` is the panel, capsule, overlay and draw surface, styled with `system.css` from the mockups.
- `fixtures/` holds the test data. `scripts/make-fixtures.sh` regenerates it.
- `scripts/` holds `run-linux.sh`, `play-fixture-call.sh` and `check-e2e.sh`.
