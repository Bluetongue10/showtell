# Notices

showtell is Copyright (c) 2026 Kaito Nakamichi and is released under the MIT License. The text is in [LICENSE](LICENSE).
The MIT License covers everything in this repository that is not listed below, including the Showtell "Pixel pulse"
mark (`assets/logo/`, `app/ui/assets/logo*.svg`, `app/src-tauri/icons/`, `design/refs/jt-1.svg`,
`design/refs/jt-1-1024.png`) and the icons and clouds that `design/mockups/tools/gen_assets.py` draws.

This file lists what showtell includes or uses that comes from someone else. The licence text of every Rust crate and
every C and C++ component linked into the app and the CLI is in [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md).
The macOS app carries `LICENSE`, `NOTICE.md` and `THIRD-PARTY-LICENSES.md` in `showtell.app/Contents/Resources`.

## Fonts

showtell ships two fonts and loads nothing else.

| Font | Files | Licence |
|---|---|---|
| Geist | `app/ui/fonts/Geist-Variable.woff2` | SIL Open Font License 1.1 |
| Geist Mono | `app/ui/fonts/GeistMono-Variable.woff2` | SIL Open Font License 1.1 |

Copyright (c) 2023 Vercel, in collaboration with basement.studio. The files are unmodified: their SHA-256 sums are those
of `Geist-Variable.woff2` and `GeistMono-Variable.woff2` in the `geist` 1.10.0 package on npm
(https://github.com/vercel/geist-font), whose `package.json` gives the licence as OFL-1.1. The licence text,
`app/ui/fonts/OFL-Geist.txt`, is the `LICENSE.txt` of that package. It declares no Reserved Font Name.

The design sources also carry Geist Pixel Square (`design/mockups/src/fonts/GeistPixel-Square.woff2`, the same
package and licence, text in `design/mockups/src/fonts/OFL-Geist.txt`). The built mockups in `design/mockups/*.html`
and the reports in `reports/` embed these fonts as base64. They fall under the same licence, whose text is in those
two `OFL-Geist.txt` files.

## JPEG encoding

The live preview is sent to the setup screen as JPEG, encoded by the `jpeg-encoder` crate (MIT or Apache-2.0, and the
IJG licence for the part of its transform that comes from libjpeg). This software is based in part on the work of the
Independent JPEG Group. Their texts are in THIRD-PARTY-LICENSES.md.

## Speech model

showtell transcribes on the device with transcribe.cpp (MIT, see THIRD-PARTY-LICENSES.md) and a speech model. The
model is not in this repository and is not in the app. The app downloads it from Hugging Face on first use
(`crates/showtell-media/src/transcribe.rs`).

> Speech recognition uses NVIDIA's Parakeet TDT 0.6B v3
> (https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3), licensed under the Creative Commons Attribution 4.0
> International licence (CC BY 4.0, https://creativecommons.org/licenses/by/4.0/). It was converted to GGUF and
> quantised to Q8_0 by handy-computer (https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v3-gguf) for
> transcribe.cpp. The weights were not retrained or fine-tuned.

The model cards of both repositories give `license: cc-by-4.0`. The NVIDIA card says "Use of this model is governed by
the CC-BY-4.0 license". The handy-computer repository's `NOTICE` records the change: converted from the NVIDIA model at
commit 6d590f7 to GGUF, with the Q8_0 file stored at reduced numeric precision. The model file in use is
`parakeet-tdt-0.6b-v3-Q8_0.gguf`. Nothing in showtell's MIT License applies to the model.

## MPL-2.0 crates

Four crates linked into the app are under the Mozilla Public License 2.0: cssparser, dtoa-short, option-ext and
selectors. They are used as published on crates.io, unmodified. Their source is at
https://crates.io/crates/NAME and at the repositories listed in THIRD-PARTY-LICENSES.md, which also holds the licence
text. The MPL covers those crates' own files only.

## Programs showtell runs but does not ship

- ffmpeg. showtell starts the `ffmpeg` that you installed and does not include it. Its licence is the one your copy
  came with. Builds that offer `libx264`, which showtell asks for, are GPL builds. Because ffmpeg runs as a separate
  program, that does not apply to showtell. If a release ever bundles an ffmpeg binary, its licence text and source
  offer have to ship with it.
