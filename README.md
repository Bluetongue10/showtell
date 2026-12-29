# <img src="assets/logo/logo.svg" width="44" alt=""> showtell

Record a monitor or an open application window, narrate a walkthrough, or capture both sides of a meeting. Draw on the screen and mark moments while recording. Review the video, transcript, and key frames together, then use **Copy for agent** to copy instructions for referencing the recording, and paste them into the chat of any coding agent.

## Choose a monitor or window

showtell automatically discovers connected monitors and open application windows (excluding its own windows, hidden or tiny windows, and desktop/panel windows). Minimised windows and windows on another workspace are not listed.

- **In the app.** The setup screen shows what will record: the chosen monitor or window by name and size, above a live preview of it. Under the preview is a card for each monitor with its number, name, resolution and a live thumbnail; click one to record that monitor. Click **Window** to open a list of open application windows (app name, title, and size), and click **Refresh** in that list after plugging in a display or opening a window. Your selection is saved in settings. A window whose app restarted gets a new id, so showtell looks for it again: the one window of the same app with the same title. It records that window, says so on the capsule, and saves its new id. If the chosen monitor or window is gone, its title changed, or several windows of the app have its title, showtell records the main display for that one recording and says why on the capsule, so you can cancel. Your saved choice stays, so an external monitor you unplugged is picked again next time. **Region** is disabled in this build. Past recordings and **Import video and transcript…** are behind the **Library** button in the header.
- **In the CLI.** List available sources and record one directly:

```
showtell sources                 # list monitors and windows (--json for machine output)
showtell record --display <id>   # record a specific monitor (ID or name)
showtell record --window <id>    # record a specific window
```

The CLI does not fall back: an unknown `--display` or `--window` is an error.

The **Native**, **1080p** (default), and **720p** resolution presets scale the chosen monitor or window without upscaling. Each bundle records the captured source in `manifest.json` under `source` (`kind`, `id`, `name`, `width_px`, `height_px`, `scale`, plus `app` and `title` for windows). `scale` is the display's pixels per point, 2 on a Retina display, so an agent can turn positions in the video into CSS pixels.

## Choose the microphone

Press **Change** on the **Mic** row of the setup screen to pick a microphone, or keep **System default**. On Linux the list is what `pactl list short sources` gives, without the monitors of outputs, which **System audio** records. On macOS it is every microphone the system knows. If the chosen one is not connected when a recording starts, the system default records, and the capsule says so.

While you record, the capsule shows **No mic audio** in place of the mic meter (**No mic** in Meeting mode) when nothing has come from the mic for 10 seconds, or at once when the mic cannot be recorded. It goes away when sound comes. A mic that cannot be recorded, because it was unplugged, has no permission or has no sound server, does not stop the recording: the screen records on with silence for the mic, and the bundle's `README.md` and `manifest.json` (`audio.tracks[].missing`) say why.

## When transcription fails

The bundle is made anyway, with the video, the drawings, the key frames and an empty transcript. `README.md`, `manifest.json` (`transcript.error`), `showtell show` and the MCP `get_brief` say why, so an agent knows the recording is not silent. **Transcribe again** in Review, or `showtell process ~/Recordings/showtell/.work/<id>`, processes the kept capture again and fills the words in.

## Choose how much detail your agent gets

After you stop, showtell looks through the video and adds a key frame each time the screen changed, so your agent sees the pages and dialogs you clicked through even when you drew nothing. **Detail** sets how closely it looks:

- **Full** (default) looks every 0.5 s and always catches a screen that stays up for a second.
- **Light** looks every 2 s and skips screens you leave quickly, so there are fewer screenshots for your agent to read.

On the command line, pass `--cadence balanced` for Full or `--cadence lite` for Light to `showtell record`, `process` or `import`. It also takes `heavy` (every 0.25 s) and a number of seconds from 0.2 to 10. A bundle holds up to 20 key frames, or 40 when it looks more often than every 0.5 s. [SPEC.md](SPEC.md#screenshot-cadence) has the exact rules.

## Clicks and the app in front

While you record, showtell notes which app is in front with its window title, and each mouse click with where it landed. Your agent gets them as repro steps instead of guessing from the frames where you clicked:

```
- 0:00 (0 ms) in front: Firefox, "Login · Acme"
- 0:07 (7120 ms) clicked (1180, 36) in Firefox, "Login · Acme"
- 0:12 (12000 ms) in front: Terminal, "zsh"
```

They are in the bundle's `README.md` under **Steps**, in `manifest.json` under `steps`, and in the timeline of `showtell show` and MCP `get_brief`. Positions are pixels of the video, like the drawings. Clicks outside the recorded monitor or window, clicks while paused, and clicks on showtell's own windows are left out.

**Keys you type are never recorded.** showtell asks the system for mouse buttons only, so passwords and tokens you type during a demo stay out of every recording. To record no steps at all, turn off **Clicks and apps** in the setup screen (or pass `--no-steps` to `showtell record`). On macOS the click watcher may need Input Monitoring; without it the recording has the app in front but no clicks, and its README says why. [SPEC.md](SPEC.md#repro-steps) has the details.

## Choose the speech model

showtell transcribes on your device. It starts with an English-only model, so you download one language and nothing more. Press **Change** on the **Speech model** row in the setup screen to switch, or use the command line:

```
showtell models list                      # the models, the one in use (*), and which are on this computer
showtell models use parakeet-tdt-0.6b-v3  # use another; it downloads the first time a recording is transcribed
```

| Model | Language | Size | Licence |
|---|---|---|---|
| `parakeet-tdt-0.6b-v2` (default) | English only | 730 MB | CC BY 4.0 |
| `parakeet-tdt-0.6b-v3` | Multilingual, 25 European languages | 740 MB | CC BY 4.0 |
| `parakeet-tdt_ctc-110m` | English only | 135 MB | CC BY 4.0 |

All three run on an 8 GB computer, and the app holds one in memory only while it transcribes. It starts loading the model when you start a recording, so the countdown hides most of the wait, and lets it go two minutes after the live transcript and processing are done with it. Idle, the app holds about 170 MB instead of about 710 MB. To add a model of your own, press **Add model…** in the same dialog, or:

```
showtell models add ~/models/german.gguf --label "German dictation" --language multilingual --note "German only"
showtell models add https://example.com/german.gguf --label "German" --sha256 <hex> --use
showtell models remove german-dictation
```

A model is a GGUF file that transcribe.cpp 0.6.0 loads and that gives word times, such as another Parakeet model (Whisper does not give word times, so it is refused). A file on your computer is read where it is, and a URL (https only) is downloaded once, on first use, into showtell's models folder. Removing a model you added deletes only that downloaded copy, never a file you pointed to. Each bundle's `transcript.json` names the model that transcribed it. `SHOWTELL_MODEL=/path/to/model.gguf` makes one run use that file whatever is chosen. The licence of a model you add is the one it comes with.

## Use recordings from a coding agent

**Copy for agent** in Review copies one prompt that works in any agent. It tells the agent how to reference the recording's files: the `showtell` commands below for that recording, and no speech or pictures. An agent that does not find `showtell` reads the recording's `README.md` instead.

The `showtell` CLI finds a recording and prints the part an agent needs, as short text with absolute file paths. `latest` and `show` print the folder that holds the frames once, then one short line for each frame with its time, its file name and the drawing or the reason it was taken for. A bundle can have 40 frames, so this keeps the text small. `--json` and `frames --path` print the full path of every frame.

```
showtell list --since 7d                 # recordings, newest first
showtell latest                          # the newest one: speech, drawings, clicks and key frames in time order
showtell search "pay button"             # where it was said, in every recording
showtell show latest@a1                  # one moment: its frame, the drawings and the words around it
showtell marks latest                    # each drawing and mark, with its words and its frame
showtell transcript latest --from 1:20 --to 2:00
showtell frames latest --near 1:20       # the nearest key frame, or the exact frame if none is within 2 s
showtell frames latest@a1 --crop         # only what a drawing or mark points at, at full size
showtell latest --wait                   # block until the next recording is ready
showtell check latest@a1                 # after a fix: does what a1 points at look different now?
```

**Name a recording** with `latest`, its id or the start of the id, its folder name, or a path. **Name a moment** by adding `@` and a time, or the id of a drawing, mark or key frame: `latest@1:20`, `latest@a1`, `latest@f03`. `search` and `marks` print moments in this form, so you can paste one straight into `show`, `transcript`, `marks` or `frames`. Times are `m:ss`, `h:mm:ss` or milliseconds.

- Every command takes `--json`. `transcript` also takes `--format vtt` and `--format srt`.
- `frames --exact` takes the frame at that very time from the video, even when a key frame is near. For a drawing, that is the moment the finished drawing is in the video, up to 0.25 s after the pen was lifted. Extracting needs `ffmpeg`, and the PNG is kept in the recording's `.cache/` folder. Nothing else in a recording is changed.
- `frames --crop` cuts the area around one drawing or mark out of the video, at the moment it was finished. A box, spotlight or pen stroke gives its bounding box and a margin. An arrow also gives a square around its tip, and a mark gives a square around its point, a quarter as wide as the video. A mark set from the keyboard has no point, so there is nothing to crop.
- Each drawing or mark is also a request in the recording's `README.md` and in `showtell show`: what was drawn, the words from 2 s before it began to 2 s after it ended, and three pictures. The close-up (`frames/a1.crop.png`) is cut from the frame, the before picture (`frames/a1.before.png`) is the screen 250 ms before the first stroke, without the drawing, and the frame shows the drawing. An agent that cannot run `showtell` reads the same folder. The start and end frames that show the same screen as a drawing's frame are not kept twice. The README names the captured app and window, and the language the model heard (`Transcript language: de`). `showtell marks` lists the close-up and before paths. Recordings made before this have none of these files, and read as before. See [Drawing requests](SPEC.md#drawing-requests).
- `latest --wait` gives up after 10 minutes, or after `--timeout 30m`. It then prints the command that resumes the wait without missing a recording.
- `check` takes a fresh still of the monitor or window the recording captured, and compares the area of a drawing's close-up with the screen from just before it was drawn. It prints `changed`, `unchanged` or `cannot check` and why, and the path of a picture with before, now and the changed pixels side by side, which it writes to a new temporary folder (or `--out DIR`), never into the recording. It exits 0 when the area changed, 4 when it did not and 5 when it cannot be checked, for example when the window is closed or minimised, has another size, or another window lies over it. Leave the app on screen as it was recorded. Small differences from video compression and scaling, and a mouse pointer that the recording showed passing, do not count. On macOS the app that runs `showtell`, such as your terminal, needs Screen Recording permission. See [Checking a fix](SPEC.md#checking-a-fix).
- The exit code is 0 for an answer, 1 when nothing was found, 2 for a mistake in the command and 3 for a broken recording.
- Set `SHOWTELL_LIBRARY` to read recordings from another folder than `~/Recordings/showtell`.

### Turn a recording into an issue

`showtell export` writes the requests of a recording as Markdown for a GitHub issue or a pull request comment, for a teammate or an agent that works from issues. Each request has what was drawn, the words said from 2 s before it to 2 s after it, and one picture: the close-up, or the whole frame when the recording has no close-up. A recording without its words says why at the top, and one with [repro steps](#clicks-and-the-app-in-front) lists them next under **Steps to reproduce**. It never posts anything.

```
showtell export latest --markdown                  # <recording>-issue/issue.md, with request-1.png and so on beside it
showtell export latest --markdown --out ~/issue    # into another folder
showtell export latest --gh-issue                  # <recording>-issue.md, and how to post it
showtell export latest --gh-issue --out - | gh issue create --title "Login button" --body-file -
```

`--markdown` writes `issue.md` and copies each picture beside it, with links that work where the folder goes, such as a repository or a Markdown viewer. Without `--out`, the folder is named after the recording's and is made in the current folder. To use it in a comment on GitHub, paste the text and drag the pictures in.

`--gh-issue` writes only the body, to `<recording>-issue.md` or the file `--out` names, or to stdout with `--out -`. It prints the `gh issue create --title ... --body-file ...` command that would post it, and runs nothing. GitHub's command cannot upload pictures, so it also lists the picture of each request. The body has a hidden line where each one goes, such as `<!-- Request 1: drag a1.crop.png here -->`, so open the new issue, choose Edit, and drag each file onto its line. The body names no path on your computer.

Both take a recording as the other commands do, and `--json` prints the file, the pictures, the `gh` command and the body. A recording that cannot be found gives exit code 1, a moment after `@` gives 2, and a broken recording 3.

Tell your agent about showtell once:

```
showtell integrate claude-code           # or codex, cursor, gemini, windsurf, vscode
                                         # add --dry-run to see the changes first, --remove to undo
```

This does two things, and running it again changes nothing:

- It adds the [MCP server](#mcp-server) to the app. Claude Code and Codex get it from their own command, `claude mcp add` or `codex mcp add`, and if `claude` or `codex` is not on `PATH`, showtell says so and skips this part. For the other apps, showtell writes the `showtell` entry in the app's file of servers, under `mcpServers`, and leaves the other servers and settings in that file as they are. If `showtell` has moved since, the entry is updated and keeps its variables. If `SHOWTELL_LIBRARY` is set, the entry carries it.
- It writes a skill file, `skills/showtell/SKILL.md`, in the app's folder. The agent reads it when you mention a recording, and it says to call `get_brief` first. If you edit the file, your text outside the `showtell:begin` and `showtell:end` lines is kept.

| App | `showtell integrate` | MCP server | Skill file |
|---|---|---|---|
| Claude Code | `claude-code` | `claude mcp add -s user` | `~/.claude/skills/showtell/SKILL.md` (`CLAUDE_CONFIG_DIR` moves it) |
| Codex | `codex` | `codex mcp add` | `~/.codex/skills/showtell/SKILL.md` (`CODEX_HOME` moves it) |
| Cursor (now Grok Build) | `cursor` | `~/.cursor/mcp.json` | `~/.cursor/skills/showtell/SKILL.md` |
| Gemini CLI | `gemini` | `~/.gemini/settings.json` | `~/.gemini/skills/showtell/SKILL.md` (`GEMINI_CLI_HOME` moves `~`) |
| Windsurf (now Devin Desktop) | `windsurf` | `~/.codeium/windsurf/mcp_config.json` | `~/.codeium/windsurf/skills/showtell/SKILL.md` |
| VS Code with Copilot | `vscode` | `~/.copilot/mcp-config.json` | `~/.copilot/skills/showtell/SKILL.md` (`COPILOT_HOME` moves them) |

The paths are the same on macOS, Linux and Windows, under your home folder. VS Code's Copilot agent and Copilot CLI share the `~/.copilot` files. VS Code's older per-profile `mcp.json` belongs to its Local agent, which VS Code is retiring, so showtell does not write it. Devin Desktop and Devin CLI read Windsurf's servers and skills as well as their own. Before showtell changes a file that is there, it keeps a copy as `<file>.showtell-backup`. A file of servers that is not plain JSON, such as one with comments, is left alone: showtell says so, writes the skill file without the tools, and exits with 1. `--remove` takes out only the `showtell` entry, and deletes the file if nothing else is left in it.

### Plugins for Claude Code and Codex

A plugin brings the skill and the MCP server in one install, and the app lists it with its own plugin commands. Pick either the plugin or the two parts above, not both.

```
showtell integrate claude-code --plugin   # or codex; add --dry-run to see the changes first, --remove to undo
```

This writes a plugin folder, `showtell-plugin`, in `~/.claude` or `~/.codex` (`CLAUDE_CONFIG_DIR` and `CODEX_HOME` move them), then runs the app's own commands to add it as a marketplace named `showtell` and install the plugin `showtell@showtell`. Running it again changes nothing. The plugin's server is the `showtell` that ran the command, by its full path, and carries `SHOWTELL_LIBRARY` if it was set, so `showtell` need not be on `PATH` for the MCP tools. It also takes out the MCP server and skill file that `showtell integrate <app>` wrote, so the app does not have two. Changes to an existing file keep a `.showtell-backup` of it, and a manifest that is not showtell's, or a marketplace named `showtell` from somewhere else, stops the install with nothing changed. `--remove` uninstalls the plugin and deletes its files, except any you edited. If `claude` or `codex` is not on `PATH`, the files are still written and it says so.

To install straight from this repository instead, run these. The plugin then runs `showtell` from `PATH`, so install the CLI first.

```
claude plugin marketplace add Bluetongue10/showtell && claude plugin install showtell@showtell
codex plugin marketplace add Bluetongue10/showtell && codex plugin add showtell@showtell
```

Both give an agent the `showtell` skill and the 10 MCP tools. The skill says to call `get_brief` first when the tools are loaded, which is the whole brief in one call. Without the tools, it says to read a recording in steps, smallest first: find it (`latest`, `list`, `search`), read its timeline, open the frames of drawings and marks first (`marks`, then `show <recording>@a1`, with `frames --crop` for small text), and only then read the transcript by range. After a fix, it says to run `showtell check <recording>@a1` and look at the picture before reporting back. Claude Code also gets `/showtell:latest [task]`, `/showtell:find <phrase>` and `/showtell:marks [recording]`. Ask for it by saying "read my latest recording" or "find where I talked about the pay button". Start a new session after installing, so the app loads the plugin. The files are in [`plugins/claude-code`](plugins/claude-code) and [`plugins/codex`](plugins/codex), with the marketplace files in `.claude-plugin/` and `.agents/plugins/`.

### MCP server

`showtell mcp` is an MCP server on stdin and stdout with the same answers, for agents that cannot run commands. Your agent's app starts it, and it ends with the app. It only reads, and opens no network port. It takes no stills of the screen, so `showtell check` is a command only. `showtell integrate` adds it to the apps in the table above. For another app, give it the full path of the binary and the argument `mcp`:

```json
{ "mcpServers": { "showtell": { "command": "/full/path/to/showtell", "args": ["mcp"] } } }
```

| Tool | Returns |
|---|---|
| `get_brief` | **Start here.** The timeline of speech, drawings and marks with a block for each drawing request, then JPEG pictures of each request (close-up, whole frame, the screen before it was drawn) and the other key frames, until `budget_tokens` (8000) runs out. It names what it left out |
| `wait_for_recording` | Waits for a recording to finish, up to `timeout_ms` (30000), then returns its brief. Tell your agent to wait before you record |
| `list_recordings`, `latest_recording`, `get_recording` | What recordings there are, and one recording's manifest and README |
| `get_transcript`, `search_transcripts` | What was said, by speaker, source or time, and where a phrase was said |
| `get_annotations` | Each drawing and mark, with its words and its frame |
| `get_frame`, `get_frames_near` | The picture itself and its path. `crop` returns only what a drawing or mark points at, `max_edge` (1568) scales a large picture down, and `format` is `jpeg` unless you ask for `png` |

The text files and pictures of a recording are also resources, such as `showtell://recordings/latest/README.md`, and the app is told when a new recording appears. Video and audio are never sent, only their paths.

`id` takes everything the commands take, such as `latest` and `latest@a1`. If `SHOWTELL_LIBRARY` is set when you run `showtell integrate`, the entry carries it, because Codex starts servers without your shell's variables.

## Run on Linux X11

See [the build notes](BUILD-NOTES.md) for dependencies, fixture audio, and test results. Start the app with `./scripts/run-linux.sh`. Playing recordings in Review needs two GStreamer packages that Ubuntu and Debian ship separately: `sudo apt install gstreamer1.0-libav gstreamer1.0-plugins-bad` (the H.264 and AAC decoders, and the WebVTT encoder WebKitGTK needs for the subtitle track in `video.mp4`). Without it, Review steps through key frames instead. On first use, the app downloads the transcription model. Recordings stay in `~/Recordings/showtell`. Monitor discovery uses `xrandr --listmonitors` and window discovery uses `xprop` and `xwininfo`. Capture uses `ffmpeg -f x11grab` on an area of the screen. The live preview shows the same area: the X server shrinks it (RENDER extension) and the app reads only the small result, about once a second for the chosen monitor or window and every 15 s for the other monitors' thumbnails, only while the panel shows the setup screen; it stops while recording and while the panel is hidden or minimised.

On X11, **Window** records the area the window covered on screen when recording started, without the invisible shadow margins of GTK windows. The area does not follow a window you move or resize, and anything on top of it is in the video, including showtell's own capsule. Without `xrandr`, the whole X screen shows as one display. Without `xprop` or `xwininfo`, no windows are listed. `showtell sources` and the app say which tool is missing.

While drawing, use **B** for a box, **A** for an arrow, **P** for pen, **H** for highlighter, and **S** for spotlight. Press **Esc** to return to the live display.

## Shortcuts

These work from any app. The defaults are:

| Action | Linux | macOS |
| --- | --- | --- |
| Start or stop recording | Ctrl+Alt+Shift+Space | ⌃⌥⇧Space |
| Draw | Ctrl+Alt+Shift+D | ⌃⌥⇧D |
| Pause or resume | Ctrl+Alt+Shift+P | ⌃⌥⇧P |
| Mark this moment | Ctrl+Alt+Shift+M | ⌃⌥⇧M |
| Show or hide the live transcript | Ctrl+Alt+Shift+T | ⌃⌥⇧T |
| Open the control panel | Ctrl+Alt+Shift+A | ⌃⌥⇧A |

To change them, click **Shortcuts** at the top of the control panel. Click **Record** and press the new keys, or type them, for example `Ctrl+Alt+K` or `Cmd+Shift+K`. Click **Save** to use them at once. **Reset to defaults** fills in the table above, and **Save** applies it.

A shortcut needs Ctrl, Alt or Super (⌃ or ⌘ on a Mac) so that it does not get in the way of typing. Function keys work alone. Two actions cannot share a shortcut. If the system refuses a shortcut, usually because another app holds it, the editor says so and the old one keeps working. If that happens to a saved shortcut when showtell starts, the **Shortcuts** button turns red and its tooltip names the action.

The choices are saved under `shortcuts` in `settings.json`, in `~/.config/showtell` on Linux and `~/Library/Application Support/showtell` on macOS.

## Countdown

A recording starts after a 3 s countdown, so you can switch to the app you want to show. The stopwatch beside **Start recording** sets it to 3, 2 or 1 s, or **Off**, which starts recording at once. Esc cancels a countdown. The choice is saved as `countdown_s` (0 to 3) in `settings.json`, and a value this version cannot read counts down 3 s.

## Run on macOS

showtell runs on macOS 13 or later. CI builds it for Apple Silicon. You need Homebrew's ffmpeg: `brew install ffmpeg`.

**Install the CI build.** The macOS job of the `build` workflow runs only when someone starts it (Actions, `build`, Run workflow, pick a branch) or a `v*` tag is pushed. Each green run uploads the artifact `showtell-macos-arm64`, which holds `showtell_0.1.0_aarch64.dmg` and a zipped `showtell.app`. With [gh](https://cli.github.com) signed in, `scripts/run-macos.sh` downloads the newest one, copies the app to `~/Applications`, clears the quarantine flag and opens it. To install a .dmg you downloaded from the run page yourself, use `scripts/run-macos.sh --dmg ~/Downloads/showtell_0.1.0_aarch64.dmg`.

**Build from source.** Install the Xcode Command Line Tools (`xcode-select --install`), Rust from rustup.rs and the Homebrew packages, then run the script:

```
brew install ffmpeg cmake node
scripts/run-macos.sh --source
```

This runs `cargo build --release --workspace` and `npx @tauri-apps/cli@2 build --bundles app`. It installs the app to `~/Applications` and links the `showtell` CLI into `~/.local/bin`.

**Open an unsigned build.** CI signs the app ad hoc and does not notarize it. The script clears the quarantine flag for you. If you copy the app by hand, either right-click it in Finder and choose **Open**, or run `xattr -dr com.apple.quarantine ~/Applications/showtell.app`.

**Grant access.** On first run the panel lists anything still missing and has buttons that open the right System Settings pane.
- Screen Recording. Turn on showtell under Privacy & Security > Screen Recording, then quit and reopen showtell. macOS applies this permission only after a restart.
- Microphone. Click **Allow access** in the panel, or turn on showtell under Privacy & Security > Microphone.
- Input Monitoring, for the clicks in [repro steps](#clicks-and-the-app-in-front). If a recording's README says clicks are not recorded, turn on showtell under Privacy & Security > Input Monitoring and restart it. showtell watches mouse buttons only, never keys.
- ffmpeg. If the panel says ffmpeg is missing, run `brew install ffmpeg` and click **Check again**.

On first use, the app downloads the English-only transcription model (730 MB) to `~/Library/Application Support/showtell/models`. Settings live in the same folder. Recordings stay in `~/Recordings/showtell`, the same place as on Linux, so the CLI and docs read the same on both.

The default [shortcuts](#shortcuts) are the same chord as on Linux: **⌃⌥⇧** (Control, Option, Shift) and a key. On macOS, monitor and window discovery and capture use ScreenCaptureKit (`SCContentFilter` for either a display or a single window). showtell leaves its own windows (panel, capsule, live transcript, draw toolbar) out of the capture, aligns the draw surface to the chosen monitor or window, and composites your drawings and placed marks onto `video.mp4` during processing (manifest `"overlay": "composited"`). Key frames keep both inked (`frames/fNN.png`) and clean (`frames/fNN.clean.png`) copies. Window capture leaves out the app's menus, popovers and sheets, which are separate windows. If the recorded window closes, capture ends there: the bundle still completes with the video holding its last frame, but nothing said after that point is recorded. You can pick **Native**, **1080p** (default), or **720p** under **Resolution** in the setup screen or pass `--resolution` to `showtell record`. The live preview works as on Linux, about once a second for the chosen monitor or window and every 15 s for the other monitors' thumbnails, only while the panel shows the setup screen. Each still is one run of `showtell-sck still`, which has ScreenCaptureKit shrink that display or window to the preview's size, so a 5K display costs no more to read than its preview, and nothing keeps running between stills. It leaves showtell's own windows out, as recordings do. Without Screen Recording access the stage says where to turn it on.

### Manual test on a Mac

These steps use the default [shortcuts](#shortcuts).

Walkthrough:
1. Open showtell, grant access, and keep Walkthrough selected. Put a full-screen app such as Safari on the display.
2. Press ⌃⌥⇧Space. After the countdown (3 s unless you changed it beside **Start recording**) the capsule floats at the top, above the full-screen app.
3. Press ⌃⌥⇧D. The screen dims slightly and the pointer becomes a crosshair. Draw a box (B), an arrow (A), a pen stroke (P), a highlight (H) and a spotlight (S). Press M over a spot to mark it, then Esc. Clicks now reach the app below again.
4. Talk for a few seconds, press ⌃⌥⇧P twice to pause and resume, then ⌃⌥⇧Space to stop.
5. Review opens. Check that `video.mp4` shows your drawings and marks without the capsule, panel or live transcript, that frame f02 shows your drawings in the right places, and that the transcript has your words as YOU.
6. Click **Copy for agent**, then paste into a terminal with `pbpaste`.

Meeting:
1. Pick Meeting and start. Play a video call or any video with speech.
2. CALL lines appear in the transcript overlay within a few seconds, and YOU lines when you talk. ⌃⌥⇧T hides and shows the overlay.
3. Mute the call for 10 seconds. The capsule shows "No call audio". Mute your microphone for 10 seconds. The capsule shows "No mic" in place of YOU, until you unmute and talk.
4. Stop. Review shows YOU and CALL rows, and `showtell validate ~/Recordings/showtell/<bundle>` prints `ok`.

Shortcuts:
1. Click **Shortcuts**, then **Record** beside draw. Press ⇧⌘K and click **Save**.
2. Start recording in another app. ⇧⌘K opens the draw surface and ⌃⌥⇧D does nothing.
3. Quit and reopen showtell. ⇧⌘K is still set. Use **Reset to defaults** and **Save** to go back.

The [One stroke artwork](assets/logo/) holds the app icon and its recording version, in which the record dot blinks.

## Licence

showtell is MIT licensed. [LICENSE](LICENSE) has the text. Copyright (c) 2026 Kaito Nakamichi. That covers the source, the documentation, the app artwork (the Showtell "Pixel pulse" mark in `assets/logo/`, `app/ui/assets/` and `app/src-tauri/icons/`), the fixtures and the design files.

It builds on other people's work, under their own licences:

- [NOTICE.md](NOTICE.md) covers the Geist fonts (SIL Open Font License 1.1), the speech model and the programs showtell runs but does not ship.
- [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) has the licence text of every Rust crate and every C and C++ component linked into the app and the CLI. The macOS app carries all three files in `Contents/Resources`.
- Speech recognition uses NVIDIA's Parakeet TDT 0.6B v2 ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)) by default, converted to GGUF and quantised to Q8_0 by handy-computer. The app downloads it on first use. The other models in the catalog, Parakeet TDT 0.6B v3 and Parakeet TDT-CTC 110M, are NVIDIA's under the same licence and are downloaded only if you choose them. A model you add has its own licence. No model is part of this repository or of the app bundle. [NOTICE.md](NOTICE.md) has the full attribution.
- ffmpeg is a separate program that you install. showtell runs it and does not ship it, so its licence is not part of showtell's.
