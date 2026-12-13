"""Recompute a private timing report from its numerical evidence. No USB or network."""
import argparse
import csv
from fractions import Fraction
import json
from pathlib import Path
import runpy

tool = runpy.run_path(str(Path(__file__).with_name("dual-camera.py")))


def require(condition, message):
    if not condition:
        raise ValueError(message)


def verify(root):
    def table(name):
        with (root / name).open(encoding="utf-8", newline="") as f:
            yield from csv.DictReader(f)

    def group(name):
        pairs = {}
        for row in table(name):
            n = int(row.get("take") or row["pair"])
            group = pairs.setdefault(n, {})
            model = row["camera"]
            require(model in ("x5", "x6") and model not in group, f"{name} pair {n} duplicate or unknown body")
            group[model] = row
        require(pairs and all(len(p) == 2 for p in pairs.values()), f"{name} incomplete pair")
        return pairs

    recordings = group("Paired-recordings.csv")
    photos = group("Paired-photos.csv")
    for n, pair in photos.items():
        stamps = [p["pair_x5_minus_x6_us"] for p in pair.values()]
        require(stamps[0] == stamps[1], f"photo {n} different estimates")
        if stamps[0]:
            def time(p):
                return ((int(p["relative_before_us"]) + int(p["relative_after_us"])) // 2
                        + int(p["scheduled_delay_us"]))
            require(time(pair["x5"]) - time(pair["x6"]) == int(stamps[0]), f"photo {n} wrong offset")

    frames = table("Paired-frame-map.csv")
    marks = table("Paired-bookmarks.csv")
    takes = json.loads((root / "Paired-edit-points.json").read_text(encoding="utf-8"))["takes"]
    seen = set()
    nf = nm = 0
    for take in takes:
        n = take["take"]
        require(n in recordings and n not in seen, f"unknown or repeated take {n}")
        seen.add(n)
        plan, est = take["frames"], take["estimate"]
        require(est["x6_trim_us"] - est["x5_trim_us"] == est["x5_minus_x6_us"]
                and min(est["x5_trim_us"], est["x6_trim_us"]) == 0, f"take {n} invalid trims")
        for model in ("x5", "x6"):
            r = recordings[n][model]
            require(int(r["estimated_trim_us"]) == est[f"{model}_trim_us"]
                    and int(r["estimated_overlap_us"]) == est["overlap_us"], f"take {n} timing disagrees")
        steps = [Fraction(1000000 * plan[m]["rate_den"], plan[m]["rate_num"]) for m in ("x5", "x6")]
        count = 0
        for i, j, t, gap in tool["frame_map"](plan, est):
            row = next(frames, None)
            require(row and list(map(int, row.values())) == [n, i, j, t, gap],
                    f"take {n} frame row {count} disagrees")
            exact = est["x5_minus_x6_us"] + steps[0] * i - steps[1] * j
            require(round(exact) == gap and 2 * abs(exact) <= min(steps), f"take {n} excessive frame gap")
            nf += 1
            count += 1
        require(count, f"take {n} empty map")
        for mark in tool["bookmark_pairs"](plan, est, take["highlight_offsets_us"]):
            expected = {k: str(v) for k, v in dict(take=n, **mark).items()}
            require(next(marks, None) == expected, f"take {n} bookmark {nm} disagrees")
            nm += 1
    require(seen and next(frames, None) is None and next(marks, None) is None, "unexpected map contents")
    print(f"{len(recordings)} video pairs, {len(photos)} photo pairs, {len(seen)} frame plans, "
          f"{nf} frame matches and {nm} bookmarks checked")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", type=Path, default=Path(__file__).parent)
    try:
        verify(parser.parse_args().directory)
    except (OSError, ValueError, KeyError, TypeError, ZeroDivisionError) as error:
        parser.error(str(error))
