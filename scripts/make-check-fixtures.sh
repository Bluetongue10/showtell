#!/usr/bin/env bash
# Rebuilds fixtures/check/: the area around a button as a recording shows it and as a fresh still
# shows it, for the tests of `showtell check`. A 2560x1600 screen is recorded into a 1280x800 video,
# which is the most that scaling and compression change a picture.
#   before.png       the video, the pointer away from the area
#   pointer.png      the video a moment later, the pointer over the button
#   now.png          a still of the same screen
#   now-text.png     a still after the button says "Sign in" instead of "Log in"
#   now-letter.png   a still after the last letter of "Log in" is gone
# Needs Xvfb, hsetroot, xdotool, ffmpeg, python3 with Pillow, and cargo. Rerunnable.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/fixtures/check"
WORK="$(mktemp -d)"
trap 'kill "${xvfb:-}" 2>/dev/null || true; rm -rf "$WORK"' EXIT
mkdir -p "$OUT"

cargo build --quiet --manifest-path "$ROOT/Cargo.toml" -p showtell-media --example still
still="$ROOT/target/debug/examples/still"

# The review screen at 2560x1600, and two versions with the button's label changed.
python3 -I - "$ROOT/design/mockups/png/d-review.png" "$WORK" <<'PY'
import sys
from PIL import Image, ImageDraw, ImageFont
screen, work = Image.open(sys.argv[1]).convert("RGB"), sys.argv[2]
screen.save(f"{work}/screen.png")
button = (14, 16, 18)
text = screen.copy()
draw = ImageDraw.Draw(text)
draw.rectangle([1336, 417, 1412, 447], fill=button)
draw.text((1338, 418), "Sign in", fill=(255, 255, 255), font=ImageFont.load_default(size=26))
text.save(f"{work}/text.png")
letter = screen.copy()
ImageDraw.Draw(letter).rectangle([1392, 420, 1404, 444], fill=button)
letter.save(f"{work}/letter.png")
PY

exec 3>"$WORK/display"
Xvfb -displayfd 3 -screen 0 2560x1600x24 -nolisten tcp -noreset >/dev/null 2>&1 &
xvfb=$!
for _ in $(seq 50); do [ -s "$WORK/display" ] && break; sleep 0.1; done
export DISPLAY=":$(cat "$WORK/display")"
hsetroot -center "$WORK/screen.png" >/dev/null
xdotool mousemove 2400 1500

# As showtell records an X11 display at 720p.
ffmpeg -hide_banner -loglevel error -y -thread_queue_size 1024 -f x11grab -framerate 30 -video_size 2560x1600 -draw_mouse 1 \
	-i "$DISPLAY+0,0" -t 3 -vf scale=1280:800 -c:v libx264 -preset ultrafast -tune zerolatency -crf 23 -pix_fmt yuv420p -g 60 \
	"$WORK/video.mp4" &
recording=$!
sleep 1.5
xdotool mousemove 1372 392
wait "$recording"

# As processing takes a picture from the video.
frame() {
	ffmpeg -hide_banner -loglevel error -y -threads 2 -noaccurate_seek -ss "$1" -i "$WORK/video.mp4" \
		-vf "tpad=stop_mode=clone:stop=1080000,fps=1/3600:round=up:start_time=0,null" -frames:v 1 -update 1 "$2"
}
frame 0.733 "$WORK/before.png"
frame 2.733 "$WORK/pointer.png"

xdotool mousemove 2400 1500
"$still" 0 0 2560 1600 1280 800 "$WORK/now.png"
hsetroot -center "$WORK/text.png" >/dev/null
"$still" 0 0 2560 1600 1280 800 "$WORK/now-text.png"
hsetroot -center "$WORK/letter.png" >/dev/null
"$still" 0 0 2560 1600 1280 800 "$WORK/now-letter.png"

# The area a box around the button gets, as crop_area makes it: [591, 136, 228, 163].
for name in before pointer now now-text now-letter; do
	ffmpeg -hide_banner -loglevel error -y -i "$WORK/$name.png" -vf "format=rgb24,crop=228:163:591:136" -frames:v 1 -update 1 "$OUT/$name.png"
done
ls -l "$OUT"
