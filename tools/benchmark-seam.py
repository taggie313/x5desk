"""Measure paired X6 lens disagreement locally. See docs/seam-benchmark.md."""
import argparse
import csv
import json
import subprocess
from pathlib import Path

import cv2
import numpy as np


def maps(binary, path, control=False):
    header, data = subprocess.check_output([binary, path] + (["--x5-control"] if control else [])).split(b"\n", 1)
    firmware, guard, width, fps, selected = header.decode().split()
    grid = np.frombuffer(data, "<f4").reshape(2, 2, 3600, 151, 3)
    if not np.isfinite(grid).all():
        raise ValueError("non-finite lens projection")
    return (firmware, int(guard), int(width), float(fps), int(selected)), grid


def blend(grid, half_width=7.5):
    """Mirror the default shader ramp before per-lens weights are normalized."""
    angle = np.arange(3600)[:, None] * np.pi / 1800
    cross = np.arange(-75, 76)[None, :] / 10
    z = np.cos(angle) * np.cos(np.deg2rad(cross))
    half = 3 + (half_width - 3) * np.clip((-0.9063 - z) / (0.9848 - 0.9063), 0, 1)
    share = np.clip((half - cross) / (2 * half), 0, 1)
    alpha = grid[..., 2]
    weight = alpha[:, 0] * share + alpha[:, 1] * (1 - share)
    return cross, z <= -0.9848, share, weight


def blend_rows(grid):
    for half_width in (7.5, 6, 5, 4.5):
        _, bottom, ramp, weights = blend(grid, half_width)
        for name, weight, lens in zip(("raw", "fit"), weights, grid):
            share = np.divide(ramp * lens[0, ..., 2], weight, out=ramp.copy(), where=weight > 0)
            delta = np.abs(share - ramp)[bottom]
            step = np.abs(np.diff(share, axis=1))[bottom[:, 1:] & bottom[:, :-1]]
            yield dict(variant=name, half_width=half_width,
                       max_weight_change_pp=round(100 * delta.max(), 2),
                       affected_pct=round(100 * (delta > .001).mean(), 2),
                       max_step_pp=round(100 * step.max(), 2),
                       holes=int((weight == 0).sum()))


def masks(grid):
    cross, bottom, _, weight = blend(grid)
    alpha = grid[..., 2]
    valid = (alpha >= 0.999).all(axis=(0, 1))
    belt = abs(cross) <= 3
    stats = {}
    for i, name in enumerate(("raw", "fit")):
        stats[name + "_holes"] = int((weight[i] == 0).sum())
        stats[name + "_bottom_loss_pct"] = round(100 * (1 - weight[i][bottom].min()), 3)
    stats["common_pct"] = round(100 * valid[:, 45:106].mean(), 3)
    return {"belt": valid & belt, "bottom": valid & belt & bottom}, stats


def decode(path, time, w):
    # Stream 4 stores lens 1 first. Match export::Head and Meta::reversed_tracks.
    # hstack synchronizes the two video tracks by presentation timestamp.
    cmd = ["ffmpeg", "-v", "error", "-xerror", "-ss", f"{time:.6f}", "-i", path,
           "-filter_complex", "[0:v:1][0:v:0]hstack=inputs=2:shortest=1,format=gray[out]",
           "-map", "[out]", "-frames:v", "1", "-f", "rawvideo", "-"]
    return np.frombuffer(subprocess.check_output(cmd), np.uint8).reshape(w, 2*w)


def benchmark(binary, path, count, diagnostics=False, observe=None):
    (fw, guard, w, fps, selected), grid = maps(binary, path)
    probe = json.loads(subprocess.check_output(
        ["ffprobe", "-v", "error", "-select_streams", "v", "-show_entries",
         "stream=duration,width,height,nb_frames", "-of", "json", path]))
    a, b = probe["streams"]
    if a != b or a["width"] != w or a["height"] != w:
        raise ValueError("expected two synchronized square tracks")
    duration = float(a["duration"])
    regions, stats = masks(grid)
    if not all(m.any() for m in regions.values()):
        raise ValueError("no shared overlap")
    coords = np.ascontiguousarray(grid[..., :2])
    for time in np.linspace(duration * .05, duration * .95, count):
        frame = decode(path, time, w)
        row = dict(firmware=fw, guard=guard, width=w, fps=fps, selected_fov=selected,
                   seconds=round(time, 5), **stats)
        for name, maps_xy in zip(("raw", "fit"), coords):
            eyes = [cv2.remap(eye, xy, None, cv2.INTER_LINEAR).astype(np.float32)
                    for eye, xy in zip(np.hsplit(frame, 2), maps_xy)]
            if observe:
                observe(name, time, eyes, grid[int(name == "fit")])
            if diagnostics and name == ("fit" if guard == 5 else "raw"):
                from seam_diagnostics import offsets, hotspots
                valid = (grid[int(guard == 5), ..., 2] >= .999).all(axis=0)
                row.update(hotspots(offsets(*eyes, valid)))
            delta = eyes[0] - eyes[1]
            # Reduce sensitivity to exposure differences between lenses.
            detail = delta - cv2.GaussianBlur(delta, (0, 0), 3)
            for region, mask in regions.items():
                for key, image in (("mae", delta), ("detail", detail)):
                    row[f"{name}_{region}_{key}"] = round(float(np.abs(image[mask]).mean()), 5)
        yield row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("clips", nargs="+", type=Path)
    parser.add_argument("--binary", default="target/debug/examples/seam_maps")
    parser.add_argument("--blend-only", action="store_true", help="compare mask ramps without decoding")
    parser.add_argument("--diagnostics", action="store_true", help="estimate local disparity")
    parser.add_argument("--samples", type=int, default=12)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.samples < 2:
        parser.error("use at least two samples")
    cv2.setNumThreads(2)
    with args.output.open("x", newline="") as f:
        writer = None
        for i, path in enumerate(args.clips, 1):
            if args.blend_only:
                rows = list(blend_rows(maps(args.binary, path)[1]))
            else:
                rows = list(benchmark(args.binary, path, args.samples, args.diagnostics))
            if writer is None:
                writer = csv.DictWriter(f, ["clip", *rows[0]])
                writer.writeheader()
            writer.writerows(dict(clip=i, **r) for r in rows)
            f.flush()
            print(f"Clip {i}: {len(rows)} rows", flush=True)


if __name__ == "__main__":
    main()
