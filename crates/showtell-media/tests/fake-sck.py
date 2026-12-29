#!/usr/bin/env python3
"""Stand-in for showtell-sck on Linux: same arguments, same FIFO formats and timing."""
import math, os, sys, threading, time

args = sys.argv[1:]
assert args[0] == "capture", args
opt = {args[i][2:]: args[i + 1] for i in range(1, len(args) - 1, 2)}
assert ("display" in opt) ^ ("window" in opt), opt
w, h, fps, t0 = int(opt["width"]), int(opt["height"]), int(opt["fps"]), int(opt["start-us"]) / 1e6
stop = threading.Event()
stop_at = [None]

def horizon():
    return stop_at[0] if stop_at[0] is not None else time.time()

def video(path):
    fd = os.open(path, os.O_WRONLY)
    frame = bytes([128]) * (w * h * 3 // 2)
    k = 0
    while True:
        if k <= int((horizon() - t0) * fps):
            os.write(fd, frame) if len(frame) < 65536 else [os.write(fd, frame[i:i + 65536]) for i in range(0, len(frame), 65536)]
            k += 1
        elif stop.is_set():
            break
        else:
            time.sleep(max(0, t0 + k / fps - time.time()))
    os.close(fd)

def audio(path, hz):
    """A tone, or silence at 0 Hz."""
    fd = os.open(path, os.O_WRONLY)
    n = 0
    while True:
        due = int((horizon() - t0) * 48000)
        if n < due:
            m = min(due - n, 4800)
            os.write(fd, b"".join(int(8000 * math.sin(2 * math.pi * hz * (n + i) / 48000)).to_bytes(2, "little", signed=True) for i in range(m)))
            n += m
        elif stop.is_set():
            break
        else:
            time.sleep(0.02)
    os.close(fd)

# The helper records silence for a microphone it cannot open, and says why. Here "gone" is one.
no_mic = opt.get("mic-device") == "gone"
threads = [threading.Thread(target=video, args=(opt["video"],))]
for track, hz in (("mic", 0 if no_mic else 440), ("system", 660)):
    if track in opt:
        threads.append(threading.Thread(target=audio, args=(opt[track], hz)))
for t in threads:
    t.start()
print('ready no-mic: the microphone "gone" is not connected' if no_mic else "ready", flush=True)
sys.stdin.read()
stop_at[0] = time.time()
stop.set()
for t in threads:
    t.join()
