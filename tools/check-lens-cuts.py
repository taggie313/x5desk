"""Check short stationary Rear / Front / Rear test clips without a camera.

Needs ffmpeg, ffprobe and numpy. Use a stable scene with distinct views,
two switches symmetrically spaced around the middle, and no other motion.
Threshold crossings are evidence about this test, not a general cut detector.
"""
import argparse
from fractions import Fraction
import json
from pathlib import Path
import subprocess
import sys

import numpy as np


def timestamps(packets, index):
    times = np.array(sorted(float(p["pts_time"]) for p in packets if p["stream_index"] == index))
    if len(times) < 2 or not np.all(np.isfinite(times)):
        raise ValueError("insufficient packet timestamps")
    if np.any(np.diff(times) <= 0):
        raise ValueError("duplicate presentation timestamp")
    return times - times[0]


def crossings(t, frames):
    if len(frames) != len(t) or t[-1] < 8:
        raise ValueError("need at least eight seconds and one decoded frame per packet")
    # Ignore exposure changes by comparing contrast-normalized grayscale images.
    images = frames.astype(np.float32)
    images -= images.mean(axis=1, keepdims=True)
    images /= np.maximum(images.std(axis=1, keepdims=True), 1)
    opening = np.median(images[(t >= 1) & (t <= 2)], axis=0)
    distance = np.abs(images - opening).mean(axis=1)
    middle = np.median(distance[(t > t[-1] * .42) & (t < t[-1] * .58)])
    end = np.median(distance[t > t[-1] - 1])
    if not np.isfinite(middle) or middle <= .4 or end >= .4 * middle:
        raise ValueError("views too similar or no return to the original view")
    cuts = t[:-1][np.diff(distance > middle / 2)]
    if len(cuts) != 2 or cuts[1] - cuts[0] <= 2:
        raise ValueError(f"expected two separated transitions, saw {len(cuts)}")
    return cuts.round(3).tolist()


def inspect(path, control=False):
    file = str(path.resolve(strict=True))
    meta = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-show_entries",
        "packet=stream_index,pts_time:stream=index,codec_type,width,height,avg_frame_rate",
        "-of", "json", file,
    ], timeout=60))
    video, = (s for s in meta["streams"] if s["codec_type"] == "video")
    audio, = (s for s in meta["streams"] if s["codec_type"] == "audio")
    t = timestamps(meta["packets"], video["index"])
    a = timestamps(meta["packets"], audio["index"])
    if not 8 <= t[-1] <= 45 or len(t) > 6000:
        raise ValueError("use an 8–45 second test clip")
    w, h = 96, 64
    data = subprocess.check_output([
        "ffmpeg", "-nostdin", "-xerror", "-v", "error", "-i", file,
        "-map", "0:v:0", "-vf", f"scale={w}:{h},format=gray",
        "-fps_mode", "passthrough", "-f", "rawvideo", "-",
    ], timeout=180)
    frames = np.frombuffer(data, np.uint8).reshape(-1, w*h)
    if len(frames) != len(t):
        raise ValueError("decoded frame count differs from video packet count")
    cuts = [] if control else crossings(t, frames)
    rate = Fraction(video["avg_frame_rate"])
    if rate <= 0:
        raise ValueError("missing or invalid average video rate")
    # A gap reduces the average rate. Use the typical interval in this
    # fixed-rate test instead of treating every frame as a little longer.
    steps = np.diff(t)
    gaps = np.flatnonzero(steps > 1.5 * np.median(steps))
    return {
        "width": video["width"], "height": video["height"],
        "fps": str(rate), "frames": len(t), "cuts_s": cuts,
        "video_max_ms": round(float(np.diff(t).max()) * 1000, 3),
        "audio_max_ms": round(float(np.diff(a).max()) * 1000, 3),
        "video_gaps": len(gaps),
        "video_gap_start_s": t[gaps].round(3).tolist(),
        "video_gap_ms": (steps[gaps] * 1000).round(3).tolist(),
        "audio_gaps": int(np.sum(np.diff(a) > 1.5 * np.median(np.diff(a)))),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--control", action="store_true",
                        help="check timing on a matching clip without lens switches")
    parser.add_argument("clips", type=Path, nargs="+")
    bad = False
    args = parser.parse_args()
    for i, path in enumerate(args.clips, 1):
        try:
            result = inspect(path, control=args.control)
            bad |= bool(result["video_gaps"] or result["audio_gaps"])
            print(json.dumps({"clip": i, **result}))
        except (ValueError, KeyError, OSError, subprocess.SubprocessError, ZeroDivisionError) as exc:
            print(f"clip {i} failed: {exc}", file=sys.stderr)
            bad = True
    return int(bad)


if __name__ == "__main__":
    sys.exit(main())
