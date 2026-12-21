#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.md: the licence text of every Rust crate the shipped programs link, plus the
components that transcribe.cpp vendors.

    scripts/make-notices.py            # rewrite THIRD-PARTY-LICENSES.md
    scripts/make-notices.py --check    # fail if the file is out of date with Cargo.lock

The set is what `cargo tree -e normal` lists for showtell-app and showtell-cli on the three targets the project builds
for, without proc macros. Build-time tools are not in the programs, so they need no notice.
Every text comes from the crate's own published package in the cargo registry. Nothing is written from memory.
A crate whose package carries no text for the licence it is used under is listed under "Texts to add", with its
repository, and --check fails while that list is not empty unless the crate is named in MISSING_OK.
Needs the crates fetched: run `cargo fetch --locked` first.
"""
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-LICENSES.md"
TARGETS = ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu"]
PROGRAMS = ["showtell-app", "showtell-cli"]
# When a crate offers a choice, take the first of these that it offers and that ships a text.
PREFER = ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "0BSD", "Unicode-3.0", "CC0-1.0", "MIT-0", "Unlicense", "MPL-2.0"]
# The pieces of transcribe.cpp that are not crates. Paths are inside the transcribe-cpp-sys package.
VENDORED = [
    ("ggml", "MIT", "ggml/LICENSE", "https://github.com/ggml-org/ggml"),
    ("Silero VAD (C++ translation, no model)", "MIT", "src/third_party/silero_vad/LICENSE", "https://github.com/snakers4/silero-vad"),
    ("miniz", "MIT", "src/third_party/miniz/LICENSE", "https://github.com/richgel999/miniz"),
]
MISSING_OK: set[str] = set()
EXTRA = ROOT / "scripts" / "notices-extra"  # texts for crates whose package carries none; SOURCES.txt says where each came from
OBJC2 = ("block2", "dispatch2", "objc2")  # and every objc2-*: one repository, one MIT text
# selectors is MPL-2.0 and publishes no text. The MPL-2.0 text has no per-project line, so cssparser's file stands for it.
BORROW = {"selectors": "cssparser"}


def cargo(*args):
    return subprocess.run(["cargo", *args, "--locked", "--offline"], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def shipped():
    """(name, version) of every crate the programs link, as `cargo tree` resolves them. Proc macros run in the
    compiler and are not in the programs."""
    out = set()
    for target in TARGETS:
        for program in PROGRAMS:
            tree = cargo("tree", "-e", "normal", "--prefix", "none", "--target", target, "-p", program)
            for line in tree.splitlines():
                m = re.match(r"(\S+) v(\S+)(.*)", line)
                if m and "(proc-macro)" not in m.group(3) and "(/" not in m.group(3):
                    out.add((m.group(1), m.group(2)))
    return out


def dnf(expr):
    """An SPDX expression as a list of alternatives, each a list of licence ids (AND). WITH stays inside its id."""
    toks = re.findall(r"\(|\)|[^\s()]+", expr.replace("/", " OR "))
    pos = 0

    def peek():
        return toks[pos] if pos < len(toks) else None

    def or_():
        nonlocal pos
        alts = and_()
        while peek() == "OR":
            pos += 1
            alts = alts + and_()
        return alts

    def and_():
        nonlocal pos
        alts = atom()
        while peek() == "AND":
            pos += 1
            rhs = atom()
            alts = [a + b for a in alts for b in rhs]
        return alts

    def atom():
        nonlocal pos
        t = toks[pos]
        pos += 1
        if t == "(":
            alts = or_()
            pos += 1
            return alts
        if peek() == "WITH":
            t = f"{t} WITH {toks[pos + 1]}"
            pos += 2
        return [[t]]

    return or_()


def rank(alt):
    return max((PREFER.index(a) if a in PREFER else len(PREFER) + 1) for a in alt)


def detect(text):
    """Which licence a file holds, from its words. Only the licences the dependency set uses."""
    t = re.sub(r"\s+", " ", text)
    if "Independent JPEG Group" in t and "Conditions of distribution and use" in t:
        return "IJG"
    if "UNICODE LICENSE V3" in t.upper():
        return "Unicode-3.0"
    if "Apache License" in t and "Version 2.0" in t:
        return "Apache-2.0"
    if "Mozilla Public License Version 2.0" in t:
        return "MPL-2.0"
    if "Permission is hereby granted, free of charge" in t:
        return "MIT"
    if "Redistribution and use in source and binary forms" in t:
        return "BSD-3-Clause" if "Neither the name" in t else "BSD-2-Clause"
    if "Permission to use, copy, modify, and/or distribute" in t:
        return "ISC"
    if "Zlib" in t[:200] or "This software is provided 'as-is'" in t:
        return "Zlib"
    if "This is free and unencumbered software released into the public domain" in t:
        return "Unlicense"
    if "CC0 1.0" in t or "Creative Commons Zero" in t:
        return "CC0-1.0"
    if "Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee" in t:
        return "0BSD"
    return None


def licence_files(pkg_dir):
    found = {}
    notices = []
    for f in sorted(pkg_dir.iterdir()):
        if not f.is_file():
            continue
        n = f.name.upper()
        if re.match(r"(LICEN[CS]E|COPYING|UNLICENSE)", n):
            text = f.read_text(encoding="utf-8", errors="replace").strip("\n")
            hint = {"MIT": "MIT", "APACHE": "Apache-2.0"}
            kind = detect(text)
            if kind is None:
                kind = next((v for k, v in hint.items() if k in n), None)
            if kind:
                found.setdefault(kind, []).append(text)
        elif re.match(r"NOTICE", n):
            notices.append(f.read_text(encoding="utf-8", errors="replace").strip("\n"))
    return found, notices


def main():
    check = "--check" in sys.argv
    wanted = shipped()
    meta = json.loads(cargo("metadata", "--format-version", "1"))
    pkgs = sorted((p for p in meta["packages"] if (p["name"], p["version"]) in wanted), key=lambda p: (p["name"], p["version"]))
    assert len(pkgs) == len(wanted), f"not in cargo metadata: {wanted - {(p['name'], p['version']) for p in pkgs}}"

    groups = {}  # (licence, text hash) -> {"text": ..., "crates": [...]}
    notices = {}  # text -> crates
    missing = []
    election = {}  # licence expression -> elected, for the summary
    for p in pkgs:
        pkg_dir = Path(p["manifest_path"]).parent
        have, notes = licence_files(pkg_dir)
        extra = EXTRA / f'{p["name"]}-{p["version"]}'
        if p["name"].startswith(OBJC2):
            extra = EXTRA / "objc2-repo"
        if extra.is_dir():
            for kind, texts in licence_files(extra)[0].items():
                have.setdefault(kind, texts)
        if p["name"] in BORROW:
            donor = next(q for q in pkgs if q["name"] == BORROW[p["name"]])
            for kind, texts in licence_files(Path(donor["manifest_path"]).parent)[0].items():
                if kind == "MPL-2.0":
                    have.setdefault(kind, texts)
        expr = p["license"] or ""
        alts = sorted(dnf(expr), key=rank) if expr else []
        pick = next((a for a in alts if all(x.split(" WITH ")[0] in have for x in a)), None)
        if pick is None:
            missing.append((p, alts[0] if alts else ["?"]))
            continue
        election.setdefault(expr, set()).add(" AND ".join(pick))
        label = f'{p["name"]} {p["version"]}'
        for lic in pick:
            base = lic.split(" WITH ")[0]
            for text in dict.fromkeys(have[base]):
                key = (lic, hashlib.sha256(re.sub(r"\s+", " ", text).encode()).hexdigest())
                g = groups.setdefault(key, {"text": text, "crates": []})
                g["crates"].append((label, p["repository"]))
        for n in dict.fromkeys(notes):
            notices.setdefault(n, []).append(label)

    lines = [
        "# Third-party licences",
        "",
        "This file is generated by `scripts/make-notices.py` from `Cargo.lock`. Do not edit it by hand.",
        "",
        "showtell itself is MIT licensed (see [LICENSE](LICENSE)). The programs link the Rust crates below, and the speech",
        "engine links the three C and C++ components that transcribe.cpp vendors. Each is used under the licence named in its",
        "heading. Where a crate offers a choice of licence, the one used is the first of MIT, Apache-2.0, BSD, ISC, Zlib and",
        "the others that the crate offers and ships a text for. The text of each licence is the crate's own file, unchanged.",
        "Licences of the other things showtell ships or uses (fonts, the logo, the speech model) are in [NOTICE.md](NOTICE.md).",
        "",
        f"{len(pkgs)} crates are linked on macOS (Apple silicon and Intel) and Linux.",
        "",
    ]
    mpl = [c for (lic, _), g in groups.items() if lic == "MPL-2.0" for c in g["crates"]]
    if mpl:
        lines += [
            "## Source of the MPL-2.0 crates",
            "",
            "These crates are under the Mozilla Public License 2.0. They are used unmodified, exactly as published on crates.io,",
            "so their source is the crate at the version named, at https://crates.io/crates/NAME/VERSION, and in the repository",
            "listed beside each one. showtell's own files are not covered by the MPL.",
            "",
        ]
        for label, repo in sorted(set(mpl)):
            lines.append(f"- {label}: {repo}")
        lines.append("")

    lines += ["## Rust crates", ""]
    for (lic, _), g in sorted(groups.items(), key=lambda kv: (kv[0][0], kv[1]["crates"][0][0])):
        names = sorted(set(g["crates"]))
        lines += [f"### {lic}", "", "Used by: " + ", ".join(f"[{n}]({r})" if r else n for n, r in names), "", "```", g["text"], "```", ""]

    if notices:
        lines += ["## NOTICE files that ship with crates", "", "Apache-2.0 asks that these are kept with the software.", ""]
        for text, crates in sorted(notices.items(), key=lambda kv: kv[1][0]):
            lines += [f"### {', '.join(sorted(set(crates)))}", "", "```", text, "```", ""]

    sys_dirs = [p for p in pkgs if p["name"] == "transcribe-cpp-sys"]
    lines += ["## C and C++ vendored by transcribe.cpp", "",
              "These are compiled into the speech engine (the `transcribe-cpp-sys` crate). The texts are the files of that package.", ""]
    if sys_dirs:
        base = Path(sys_dirs[0]["manifest_path"]).parent
        for name, lic, rel, repo in VENDORED:
            text = (base / rel).read_text(encoding="utf-8").strip("\n")
            assert detect(text) == lic, f"{rel} is not {lic}"
            lines += [f"### {name}: {lic}", "", f"Source: {repo}. Text: `{rel}` in transcribe-cpp-sys {sys_dirs[0]['version']}.", "", "```", text, "```", ""]

    if missing:
        lines += ["## Texts to add", "",
                  "The published package of each crate below carries no file for the licence it is used under. Its text has to be",
                  "taken from the repository named, then added to this script, before a binary is shipped.", ""]
        for p, alt in missing:
            lines.append(f"- {p['name']} {p['version']} ({p['license']}), used under {' AND '.join(alt)}: {p['repository']}")
        lines.append("")

    text = "\n".join(lines).rstrip("\n") + "\n"
    unresolved = [p["name"] for p, _ in missing if p["name"] not in MISSING_OK]
    if check:
        if not OUT.exists() or OUT.read_text() != text:
            print("THIRD-PARTY-LICENSES.md is out of date: run scripts/make-notices.py", file=sys.stderr)
            return 1
        if unresolved:
            print("licence text is missing for: " + ", ".join(unresolved), file=sys.stderr)
            return 1
        print(f"THIRD-PARTY-LICENSES.md is up to date ({len(pkgs)} crates)")
        return 0
    OUT.write_text(text)
    print(f"wrote {OUT.name}: {len(pkgs)} crates, {len(groups)} licence texts, {len(missing)} without a text")
    for p, alt in missing:
        print(f"  no text: {p['name']} {p['version']} ({p['license']})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
