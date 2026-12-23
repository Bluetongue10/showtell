# Security policy

## Reporting a vulnerability

Please do not open a public issue for a security problem. Use GitHub's private reporting instead: open the **Security** tab of this repository and choose **Report a vulnerability**.

Include what you found, the version or commit, your OS, and steps to reproduce it. Expect a first reply within 7 days. We will tell you when a fix ships, and credit you if you want.

## Supported versions

Only the latest commit on `main` and the latest release get fixes.

## What is in scope

showtell records your screen and voice, and writes the result to a folder on your computer. These are the areas where a bug is a security bug:

- **Recordings leaving the device.** The app transcribes locally. It should not send recordings, transcripts or frames anywhere. The one network use is downloading a speech model, from the built-in catalog or from a URL you give to `showtell models add`.
- **Reading a recording.** `showtell` and `showtell mcp` read bundles written by someone else. A crafted `manifest.json`, path or frame that escapes the recording folder, runs a command or crashes the reader is in scope. `showtell mcp` is meant to be read-only.
- **Model files.** A download over anything but https, or one that is used although it does not match the `--sha256` you gave.
- **Agent integration.** `showtell integrate` writes into `~/.claude` and `~/.codex`, and runs `claude mcp add` or `codex mcp add`. Writing outside those folders, or running anything else, is in scope.
- **Capture permissions.** Capturing the screen or microphone without the OS permission, or capturing windows the user did not choose.

Out of scope: a recording that contains secrets because they were on screen or spoken, issues that need an attacker who already controls your account, and bugs in ffmpeg, Tauri or other dependencies that we cannot fix here (report those upstream, and tell us if we should update).

## Handling recordings

A recording can hold passwords, tokens and private conversations. Review a bundle before you attach it to an issue or give it to an agent, and never post one publicly without checking it.
