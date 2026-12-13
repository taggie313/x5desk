"""Decode short camera test clips and report video bitrate and signal.

Use the originals. A proxy, a black picture, and a valid clip can all have
a plausible duration. Never infer HDR processing or tracking from these stats.
"""
import argparse
import csv
import json
from pathlib import Path
import subprocess
import sys


def inspect(path):
    streams = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-select_streams", "V", "-show_entries",
        "stream=index,codec_name,width,height,color_transfer,bit_rate",
        "-of", "json", str(path),
    ]))["streams"]
    if not streams:
        raise ValueError("no video stream")
    rows = []
    for stream in streams:
        # Decode all frames. Sample one small full-range grayscale frame a second.
        raw = subprocess.check_output([
            "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", str(path),
            "-map", f"0:{stream['index']}", "-vf", "fps=1,scale=160:90,format=gray",
            "-f", "rawvideo", "-",
        ])
        if not raw or len(raw) % (160 * 90):
            raise ValueError("missing or incomplete sample")
        rows.append((path.name, stream["index"], stream["codec_name"],
                     stream["width"], stream["height"], stream.get("color_transfer", ""),
                     stream.get("bit_rate", ""), len(raw) // (160 * 90),
                     min(raw), max(raw), "dark" if max(raw) <= 4 else "signal"))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=Path)
    args = parser.parse_args()
    out = csv.writer(sys.stdout)
    out.writerow(["file", "stream", "codec", "width", "height", "transfer",
                  "video_bps", "samples", "min_gray", "max_gray", "check"])
    failed = False
    for path in args.files:
        try:
            rows = inspect(path.resolve(strict=True))
            out.writerows(rows)
            failed |= any(row[-1] == "dark" for row in rows)
        except (OSError, ValueError, subprocess.CalledProcessError) as exc:
            print(f"{path}: {exc}", file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
