"""Offline X6 nadir strength sweep. See docs/seam-benchmark.md."""
import argparse
import csv
import math
from pathlib import Path
import runpy
import statistics
import subprocess

STRENGTHS = (-1, 0, 25, 50, 75, 100)
ZONES = ("bottom", "transition", "side", "belt")


def measure(binary, paths, writer):
    import cv2
    import numpy as np

    bench = runpy.run_path(str(Path(__file__).with_name("benchmark-seam.py")))
    writer.writerow(("clip", "frame", "fit_pct", "zone", "detail", "step"))
    for clip, path in enumerate(paths):
        (_, guard, width, _, selected), grid = bench["maps"](binary, path)
        if guard != 5 or selected != 192:
            raise ValueError("expected a corrected premium-guard video")
        duration = float(subprocess.check_output([
            "ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
            "stream=duration", "-of", "csv=p=0", path]))
        masks, _ = bench["masks"](grid)
        cross, bottom, ramp, _ = bench["blend"](grid)
        angle = np.arange(3600)[:, None] * np.pi / 1800
        distance = np.degrees(np.arccos(np.clip(-np.cos(angle) * np.cos(np.deg2rad(cross)), -1, 1)))
        u = np.clip((distance - 10) / 15, 0, 1)
        u = u * u * (3 - 2 * u)
        zones = (bottom, ~bottom & (distance < 25), distance >= 25, distance >= 0)
        raw, fit = grid[..., :2]
        variants = {}
        for pct in STRENGTHS:
            scale = 0 if pct == -1 else u + (1 - u) * (pct / 100)
            variants[pct] = (raw + (fit - raw) * np.asarray(scale)[..., None]).astype("f")
        for frame, t in enumerate(np.linspace(.05 * duration, .95 * duration, 12)):
            eyes = np.hsplit(bench["decode"](path, t, width), 2)
            for pct, maps in variants.items():
                a, b = [cv2.remap(eye, xy, None, cv2.INTER_LINEAR).astype("f")
                        for eye, xy in zip(eyes, maps)]
                diff = a - b
                detail = abs(diff - cv2.GaussianBlur(diff, (0, 0), 3))
                mix = ramp * a + (1 - ramp) * b
                step = abs(mix[:, 76] - mix[:, 74])
                for zone, mask in zip(ZONES, zones):
                    valid = mask & masks["belt"]
                    writer.writerow((clip, frame, pct, zone, detail[valid].mean(),
                                     step[valid[:, 75]].mean()))


def paired(rows):
    """Pair by clip, sample and zone, never by CSV order."""
    clips = {}
    for row in rows:
        values = tuple(float(row[k]) for k in ("detail", "step"))
        key = int(row["frame"]), row["zone"], int(row["fit_pct"])
        data = clips.setdefault(row["clip"], {})
        if key in data or not all(math.isfinite(x) and x >= 0 for x in values):
            raise ValueError("duplicate or invalid observation")
        data[key] = values
    expected = {(i, z, p) for i in range(12) for z in ZONES for p in STRENGTHS}
    if not clips or any(data.keys() != expected for data in clips.values()):
        raise ValueError("incomplete sweep")
    for clip, data in clips.items():
        for pct in STRENGTHS[1:]:
            changes = []
            for zone, metric in (("bottom", 0), ("transition", 0), ("belt", 0), ("bottom", 1)):
                raw = [data[i, zone, -1][metric] for i in range(12)]
                if min(raw) <= 0:
                    raise ValueError("zero baseline")
                changes.append(statistics.median(
                    100 * (data[i, zone, pct][metric] / raw[i] - 1) for i in range(12)))
            yield clip, pct, changes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", default="target/debug/examples/seam_maps")
    parser.add_argument("--output", help="measure originals into a new CSV, otherwise summarize CSVs")
    parser.add_argument("inputs", nargs="+")
    args = parser.parse_args()
    if args.output:
        with open(args.output, "x", newline="") as out:
            measure(args.binary, args.inputs, csv.writer(out))
        return
    print("batch,clip,fit_pct,bottom_pct,transition_pct,belt_pct,bottom_step_pct")
    for batch, path in enumerate(args.inputs):
        with open(path, newline="") as source:
            for clip, pct, changes in paired(csv.DictReader(source)):
                print(batch, int(clip), pct, *(f"{v:.2f}" for v in changes), sep=",")


if __name__ == "__main__":
    main()
