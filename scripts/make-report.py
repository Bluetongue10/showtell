#!/usr/bin/env python3
"""Build the offline review from the checked-in notes and X11 captures."""
import base64
import html
import re
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
UI = ROOT / "app/ui"
SHOTS = ROOT / "build-review/astra"
NOTES = (ROOT / "BUILD-NOTES.md").read_text()


def data(path, mime="image/png"):
    return f"data:{mime};base64,{base64.b64encode(path.read_bytes()).decode()}"


def inline(text):
    text = html.escape(text)
    text = re.sub(r"`([^`]+)`", r"<code>\1</code>", text)
    return re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", text)


def section(title):
    return NOTES.split(f"## {title}\n", 1)[1].split("\n## ", 1)[0].strip()


def bullets(title):
    return "".join(f"<li>{inline(row[2:])}</li>" for row in section(title).splitlines() if row.startswith("- "))


def milestones():
    rows = []
    for line in section("Milestones and evidence").splitlines()[2:]:
        name, result, evidence = line.strip("|").split("|")
        rows.append(f"<tr><th>{inline(name)}</th><td>{inline(result)}</td><td>{inline(evidence)}</td></tr>")
    return "".join(rows)


def figure(name, caption):
    label = html.escape(caption)
    path = SHOTS / name
    with path.open("rb") as png:
        width, height = struct.unpack(">II", png.read(24)[16:])
    return (
        f'<figure><button aria-label="Enlarge {label}">'
        f'<img loading="lazy" width="{width}" height="{height}" alt="{label}" src="{data(path)}">'
        f'</button><figcaption>{label}</figcaption></figure>'
    )


def receipt(name, label):
    log = html.escape((SHOTS / name).read_text())
    return f"<details><summary>{label}</summary><pre>{log}</pre></details>"


pairs = [
    ("Control panel", "idle", "after-idle.png"),
    ("Countdown", "countdown", "after-countdown.png"),
    ("Recording panel", "recording", "after-recording.png"),
    ("Recording capsule", "capsule", "after-capsule.png"),
    ("Live transcript", "side", "duplex/e2e-meeting-active.png"),
    ("Full-screen drawing", "draw", "duplex/e2e-meeting-draw.png"),
    ("Pause", "paused", "after-paused.png"),
    ("Caption bar", "caption", "after-caption.png"),
    ("Processing", "processing", "after-processing.png"),
    ("Review", "review", "duplex-review.png"),
    ("Capture error", "error", "after-error.png"),
]
comparison = "".join(
    f'<h3>{label}</h3><div class="grid">{figure(f"before-{key}.png", "Before · " + label)}'
    f'{figure(after, "After · " + label)}</div>' for label, key, after in pairs
)
checks = [
    ("walkthrough-live.png", "Walkthrough · live mic transcript on demand"),
    ("solo/e2e-walkthrough-draw.png", "Walkthrough · drawing at opposite corners"),
    ("solo-playing.png", "Walkthrough · playback with captions"),
    ("solo-seek.png", "Walkthrough · seek to the marked frame"),
    ("solo-annotations.png", "Walkthrough · annotation positions and times"),
    ("solo-copied.png", "Walkthrough · Copy for agent"),
    ("silent/e2e-meeting-resume.png", "Meeting · silent mic after resume"),
    ("duplex-playing.png", "Meeting · playback with both voices"),
    ("duplex-seek.png", "Meeting · seek to the marked frame"),
    ("duplex-copied.png", "Meeting · Copy for agent"),
    ("after-compact.png", "Setup · minimum window size"),
    ("after-import.png", "Library · import dialog"),
]
gallery = "".join(figure(name, caption) for name, caption in checks)
logs = "".join(receipt(name, label) for name, label in [
    ("solo/e2e-walkthrough-evidence.txt", "Walkthrough with narration"),
    ("duplex/e2e-meeting-evidence.txt", "Meeting with narration and a call"),
    ("silent/e2e-meeting-evidence.txt", "Meeting with a silent microphone"),
    ("tests.txt", "Release tests"),
    ("outlier.txt", "Timing of the old 64.6 second sample"),
    ("interrupted-run.txt", "Interrupted Walkthrough and kernel events"),
])
fonts = "".join(
    f'@font-face{{font-family:{family};src:url({data(UI / "fonts" / filename, "font/woff2")}) format("woff2")}}'
    for family, filename in [("Geist", "Geist-Variable.woff2"), ("Mono", "GeistMono-Variable.woff2"), ("Pixel", "GeistPixel-Square.woff2")]
)
style = """
*{box-sizing:border-box}body{margin:0;background:#F3F3EF radial-gradient(#0E101224 1px,transparent 1px) 0 0/14px 14px;color:#0E1012;font:15px/1.55 Geist,sans-serif}
header{background:#1A1C1F;color:white;display:flex;gap:12px;align-items:center;padding:6px 18px;font:12px Mono,monospace}
header img{width:24px}header span{margin-left:auto;color:#52EEBF}
main{max-width:1160px;margin:auto;padding:30px 24px 80px}
.hero{background:linear-gradient(100deg,#fff 42%,#C3FFF2AA 82%,transparent),var(--clouds) center/cover;padding:32px;border:1px solid #111}
h1{font:600 clamp(36px,5vw,62px)/1.04 Geist;letter-spacing:-.045em;margin:14px 0}
h2{font:32px/1.1 Pixel,monospace;margin:42px 0 16px}
h3,figcaption,.tag{font:12px/1.4 Mono,monospace}h3,.tag{text-transform:uppercase;color:#096C54;letter-spacing:.12em}h3{margin:30px 0 8px}
.card{background:white;border:1px solid #0E10121f;border-radius:14px;padding:14px 22px;box-shadow:0 8px 24px -12px #0E10122A;overflow:auto}
code,pre{font:13px/1.5 Mono,monospace}code{overflow-wrap:anywhere}pre{background:#0E1012;color:#C3FFF2;border-radius:16px;padding:22px;overflow:auto}
ul{margin:0;padding-left:20px}li{margin:9px 0}li::marker{color:#0A8A66}
table{border-collapse:collapse;width:100%;text-align:left;font-size:14px}td,th{padding:12px 10px;vertical-align:top;border-bottom:1px solid #DDD}th{width:25%}td:nth-child(2){color:#08674F}
.grid{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:16px}
figure{margin:0}figure button{display:block;width:100%;padding:0;border:1px solid #111;cursor:zoom-in;background:#17191C}figure img{display:block;width:100%;height:auto}
figcaption{margin:6px 0;color:#575C63}
summary{cursor:pointer;padding:6px 0}details pre{white-space:pre-wrap;overflow-wrap:anywhere}
dialog{max-width:98vw;border:1px solid #111;padding:0;background:#111}dialog::backdrop{background:#0E1012CC}dialog img{display:block;max-width:96vw;max-height:94vh;cursor:zoom-out}
@media(max-width:740px){.grid{grid-template-columns:1fr}header span{display:none}main{padding:16px}.hero{padding:20px}.card{padding:10px}table,tbody,tr,th,td{display:block;width:100%}th,td{border:0;padding:4px}tr{margin:12px 0}}
"""
page = f"""<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>showtell · Astra review · 17 Dec 2026</title>
<style>{fonts}:root{{--clouds:url({data(UI / "assets/clouds-band.png")})}}{style}</style>
<body><header><img src="{data(ROOT / 'assets/logo/logo-32.png')}" alt="">showtell / build report<span>Linux X11 · DISPLAY=:12</span></header>
<main><div class="hero"><div class="tag">17 December 2026 · build/overnight-linux</div><h1>Recording and review</h1>
Record the whole display, draw over it, and hand the video, transcript and marks to an agent.</div>
<h2>Astra review, 17 Dec</h2><div class="card"><ul>{bullets("Astra review, 17 Dec")}</ul></div>
<h2>Before and after</h2><p>These are X11 captures of the running app. Select any image to enlarge it. Press Escape to close.</p>
{comparison}
<h2>Playback and controls</h2><div class="grid">{gallery}</div>
<h2>Test logs</h2><div class="card">{logs}</div>
<h2>Known gaps</h2><div class="card"><ul>{bullets("What does not work, or was not checked")}</ul></div>
<h2>Run on the test desktop</h2><pre>cd /workspace/repos/agent-screen-recorder-wt/build
SHOWTELL_FAKE_MIC=fixtures/audio/narration.wav ./scripts/run-linux.sh
# In a second terminal during Meeting mode
./scripts/play-fixture-call.sh</pre>
<p>Close the app before running the end-to-end checks. Each check starts its own instance.</p>
<pre>scripts/check-e2e.sh walkthrough
scripts/check-e2e.sh meeting
SHOWTELL_FAKE_MIC= scripts/check-e2e.sh meeting</pre>
<h2>Build milestones</h2><div class="card"><table>{milestones()}</table></div>
</main><dialog aria-label="Screenshot"><img alt=""></dialog>
<script>
const dialog = document.querySelector("dialog");
for (const button of document.querySelectorAll("figure button")) {{
  button.onclick = () => {{
    dialog.firstChild.src = button.firstChild.src;
    dialog.firstChild.alt = button.firstChild.alt;
    dialog.showModal();
  }};
}}
dialog.onclick = () => dialog.close();
</script></body></html>"""
(ROOT / "reports/build.html").write_text(page)
print(f"wrote reports/build.html ({len(page) // 1024} KB)")
