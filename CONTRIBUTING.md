# Contributing to showtell

Thanks for helping. Small, focused pull requests are easiest to review.

## Set up

showtell is a Rust workspace (`crates/showtell-core`, `crates/showtell-media`, `crates/showtell-cli`, `app/src-tauri`) with a plain HTML and JavaScript UI in `app/ui`. You need:

- Rust 1.85 or later, `cmake`, `ffmpeg`, and Node 22 for the UI checks.
- On Linux, the Tauri packages. The list is in the `Install system packages` step of [`.github/workflows/ci.yml`](.github/workflows/ci.yml). Linux and macOS setup is in the [README](README.md#run-on-linux-x11) and [BUILD-NOTES.md](BUILD-NOTES.md).

## Check your change

Run these before you open a pull request. They are the same checks CI runs on Linux.

```sh
node scripts/check-titlebar.mjs
node scripts/check-panel.mjs
cargo fetch --locked && python3 scripts/make-notices.py --check
cargo test --workspace --no-fail-fast
```

Some tests need `ffmpeg`. On Linux the tests of `showtell check` and the X11 capture tests also need `Xvfb` and the X tools `xrandr`, `xprop` and `xwininfo` (the `xvfb`, `x11-xserver-utils` and `x11-utils` packages on Debian and Ubuntu). The mic capture test also needs PulseAudio (`pulseaudio` and `pulseaudio-utils`). They start private displays and a private sound server of their own. The test of the X11 click watcher also needs `xdotool`, and says it skipped when `Xvfb` or `xdotool` is missing.

If you add or update a Rust dependency, run `python3 scripts/make-notices.py` and commit the new `THIRD-PARTY-LICENSES.md`. If you change a type in `showtell-core`, regenerate the schemas (`showtell schema manifest > schema/manifest.schema.json`, and the same for `transcript`). A test fails when they are out of date.

## CI

Pull requests run the `linux` job on `ubuntu-latest`: the UI checks, the notices check and `cargo test`. The `macos` job is slower and billed at a higher rate, so it runs only when a maintainer starts it by hand or pushes a `v*` tag. Do not add triggers that run it on every pull request.

## Pull requests

- Say what changed and why, and how you checked it.
- Keep generated evidence out of the diff. `build-review/`, `reports/` and `smoke/` are ignored. They are written by `scripts/check-e2e.sh`, `scripts/make-report.py` and `scripts/ci-macos-smoke.sh`.
- Do not commit recordings, `.env` files or model files (`*.gguf`).
- Add or update a test for a behavior change. Tests live next to the code in `crates/*/src` and in `crates/*/tests`.
- By contributing you agree your work is released under the [MIT licence](LICENSE).

## Reporting bugs and security issues

Open a GitHub issue for a bug. A `showtell` bundle folder, or its `manifest.json`, helps a lot. Check it for anything private first. For a security issue, follow [SECURITY.md](SECURITY.md) and do not open a public issue.
