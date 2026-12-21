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

## Speech models

showtell transcribes on the device with transcribe.cpp (MIT, see THIRD-PARTY-LICENSES.md) and a speech model. No model
is in this repository and none is in the app. The app downloads the one you use, from Hugging Face, the first time it is
needed (`crates/showtell-media/src/models.rs`). It downloads only the one you chose: the default unless you pick another.

> Speech recognition uses NVIDIA's Parakeet TDT 0.6B v2
> (https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2), licensed under the Creative Commons Attribution 4.0
> International licence (CC BY 4.0, https://creativecommons.org/licenses/by/4.0/). It was converted to GGUF and
> quantised to Q8_0 by handy-computer (https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v2-gguf) for
> transcribe.cpp. The weights were not retrained or fine-tuned.

**Default.** Parakeet TDT 0.6B v2 is English only. The model card of NVIDIA's repository gives `license: cc-by-4.0` and
says "Use of this model is governed by the CC-BY-4.0 license". The handy-computer repository's card gives
`license: cc-by-4.0` too, and its `NOTICE` records the change: converted from the NVIDIA model at commit 1b149a3 to
GGUF, with the Q8_0 file stored at reduced numeric precision. The file in use is `parakeet-tdt-0.6b-v2-Q8_0.gguf`
(729,574,912 bytes, SHA-256 `f0d0e99cebb6d3b83f1f7069b82b5d3c2e39a54545b0da039cb4bafd9c4e5caa`), downloaded from commit
`58239cf6d0ecb0af921e7936c1e5e0a8dba91dbb` of that repository. showtell checks the SHA-256 after the download.

**Other models in the catalog.** They are downloaded only when you choose them. Each is converted and quantised to Q8_0
by handy-computer for transcribe.cpp, from the NVIDIA model named, without retraining. Each card, on both sides, gives
`license: cc-by-4.0`, and each handy-computer `NOTICE` records the conversion commit.

| Model | Source | Converted from | File | SHA-256 |
|---|---|---|---|---|
| Parakeet TDT 0.6B v3, 25 European languages | https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v3-gguf at `d8d8c32cb2017c57e5307767343e97870f8a7f53` | https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3 at 6d590f7 | `parakeet-tdt-0.6b-v3-Q8_0.gguf` | `5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7` |
| Parakeet TDT-CTC 110M, English only | https://huggingface.co/handy-computer/parakeet-tdt_ctc-110m-gguf at `1c3f0d5378fdd358905cc410a93ed9e64f52d170` | https://huggingface.co/nvidia/parakeet-tdt_ctc-110m at 431a349 | `parakeet-tdt_ctc-110m-Q8_0.gguf` | `7dd44c74a331d788a4e5f8b16913b3feb29ced22cf5613aad0e0f6cd30516296` |

Where one of these is in use, the attribution above applies with its own name and links: "Speech recognition uses NVIDIA's
Parakeet TDT 0.6B v3 (CC BY 4.0), converted to GGUF and quantised to Q8_0 by handy-computer", and likewise for
Parakeet TDT-CTC 110M.

**Models you add.** A model that you add with `showtell models add` or **Add model** is yours. It is not in the catalog,
showtell does not check its licence, and its terms are the ones it comes with.

Nothing in showtell's MIT License applies to any model. NVIDIA's Parakeet Unified English is not in the catalog because it
is under the NVIDIA Open Model License rather than CC BY 4.0.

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
