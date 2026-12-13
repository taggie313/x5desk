"""Check paired USB timing against shared audio. Needs FFmpeg, ffprobe and NumPy.

Use local original files. No audio is saved. A positive offset means the
first camera started later, so the same sound occurs later in file two.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys

import numpy as np

RATE = 16000


def read(path):
    name = str(path.resolve(strict=True))
    info = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-show_entries", "stream=codec_type,start_time",
        "-of", "json", name]))
    for kind in ("audio", "video"):
        streams = [s for s in info["streams"] if s["codec_type"] == kind]
        if not streams or any(float(s.get("start_time", "nan")) != 0 for s in streams):
            raise ValueError("Requires audio and video starting at zero")
    data = subprocess.check_output([
        "ffmpeg", "-v", "error", "-xerror", "-i", name, "-map", "0:a:0",
        "-t", "60", "-ac", "1", "-af", f"aresample={RATE}:async=1:first_pts=0",
        "-f", "f32le", "pipe:1"])
    return np.frombuffer(data, dtype="<f4")


def peak(a, b, limit):
    """Linear GCC-PHAT with a band limit and rejection of ambiguous peaks."""
    if min(np.std(a), np.std(b)) < 1e-5:
        return None
    n = 1 << (len(a) + len(b) - 1).bit_length()
    freq = np.fft.rfftfreq(n, 1 / RATE)
    cross = np.fft.rfft(b * np.hanning(len(b)), n) * np.fft.rfft(a * np.hanning(len(a)), n).conj()
    mag = np.abs(cross)
    band = (freq >= 350) & (freq <= 6500)
    # Suppress bins with little energy and reject narrow periodic sounds.
    usable = band & (mag > mag.max() * 1e-6)
    if usable.sum() < band.sum() * 0.1:
        return None
    cross[~usable] = 0
    cross[usable] /= mag[usable]
    corr = np.abs(np.fft.irfft(cross, n))
    region = np.concatenate((corr[-limit:], corr[:limit + 1]))
    index = int(np.argmax(region))
    best = region[index]
    if index in (0, 2 * limit) or best < max(0.025, 9 * np.sqrt(np.mean(region ** 2))):
        return None
    region[max(0, index - 32):index + 33] = 0
    if best < 1.5 * region.max():
        return None
    return index - limit


def compare(a, b):
    """Search independently of the cameras' clock estimate."""
    n = min(len(a), len(b))
    if n < 3 * RATE:
        return None
    lag = peak(a[:n], b[:n], 2 * RATE)
    if lag is None:
        return None
    a, b = a[max(-lag, 0):], b[max(lag, 0):]
    windows = min(len(a), len(b)) // RATE
    votes = []
    for i in range(windows):
        section = slice(i * RATE, (i + 1) * RATE)
        delta = peak(a[section], b[section], RATE // 20)
        if delta is not None and abs(delta) <= RATE // 500:
            votes.append(lag + delta)
    if len(votes) < max(3, windows // 2 + 1):
        return None
    return dict(audio_x5_minus_x6_us=round(float(np.median(votes)) * 1e6 / RATE),
                agreeing_seconds=len(votes), checked_seconds=windows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("x5", type=Path)
    parser.add_argument("x6", type=Path)
    parser.add_argument("--clock-us", type=int, help="x5_minus_x6_us from ESTIMATE")
    args = parser.parse_args()
    if args.x5.samefile(args.x6):
        raise ValueError("Choose two different files")
    result = compare(read(args.x5), read(args.x6))
    if result is None:
        print(json.dumps({"status": "inconclusive"}))
        return 2
    if args.clock_us is not None:
        result["audio_minus_clock_us"] = result["audio_x5_minus_x6_us"] - args.clock_us
    print(json.dumps({"status": "audio_match", **result}))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
