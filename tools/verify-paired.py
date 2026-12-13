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


def verify_series(rows):
    runs = {}
    for r in rows:
        name = r["run"]
        delay, index = int(r["x5_delay_us"]), int(r["shot"])
        run = runs.setdefault(name, [])
        require(abs(delay) <= 1_000_000 and (not run or delay == run[0][0]),
                f"{name} invalid or inconsistent delay")
        require(index == len(run) + 1 and index <= 3 and (not run or run[-1][1] is not None),
                f"{name} unexpected shot {index}")
        times = []
        for m in ("x5", "x6"):
            before, after, pre, post = [int(r[f"{m}_{k}_us"]) for k in
                                        ("before", "after", "pre_rtt", "post_rtt")]
            require(min(pre, post) > 0, f"{name} invalid clock round trip")
            sample = f"FIRST relative_us={before} post_us={after}\nMEDIA rtt_us={pre}/{post}"
            times.append(tool["relative_start"](sample, 20_000_000))
        delta = None if None in times else times[0] + delay - times[1]
        require(r["x5_minus_x6_us"] == ("" if delta is None else str(delta)),
                f"{name} shot {index} wrong offset")
        run.append((delay, delta))
    require(runs and all(len(v) == 3 or v[-1][1] is None for v in runs.values()), "incomplete series")
    return sum(map(len, runs.values()))


def verify_intervals(rows):
    runs = {}
    for row in rows:
        key = row["run"], int(row["spacing_ms"])
        require(key[1] in (5000, 10000), f"{key} unknown spacing")
        bodies = runs.setdefault(key, {"x5": [], "x6": []})
        model = row["model"]
        require(model in bodies and int(row["index"]) == len(bodies[model]),
                f"{key} invalid body or photo index")
        bodies[model].append(row)
    require(runs, "empty interval report")
    count = 0
    for key, bodies in runs.items():
        logs = []
        for model, photos in bodies.items():
            require(photos, f"{key} missing {model} photos")
            first = photos[0]
            pre, post = int(first["pre_rtt_us"]), int(first["post_rtt_us"])
            require(min(pre, post) > 0, f"{key} invalid clock")
            lines = [f"MEDIA rtt_us={pre}/{post}"]
            for row in photos:
                require(all(row[k] == first[k] for k in ("pixels", "pre_rtt_us", "post_rtt_us",
                                                         "stop_late_us", "stop_ack_late_us")),
                        f"{key} inconsistent capture evidence")
                lines.append("SHOT first_us={first_us} relative_us={before_us} post_us={after_us} "
                             "dims={pixels}".format(**row))
            logs.append("\n".join(lines))
        report = tool["interval_pairs"](logs)
        require(report, f"{key} unreliable timing")
        for model, photos in bodies.items():
            other = "x6" if model == "x5" else "x5"
            for i, row in enumerate(photos):
                pair = next((p for p in report["pairs"] if p[f"{model}_index"] == i), {})
                require(int(row["relative_us"]) == report[f"{model}_us"][i]
                        and row["match_index"] == str(pair.get(f"{other}_index", ""))
                        and row["x5_minus_x6_us"] == str(pair.get("x5_minus_x6_us", "")),
                        f"{key} {model} photo {i} timing mismatch")
                count += 1
    return count


def verify_stills(table):
    expected = {}
    for row in table("Paired-intervals.csv"):
        run = "interval_{}_{}s".format(row["run"], int(row["spacing_ms"]) // 1000)
        expected[run, int(row["index"]), row["model"]] = row["first_us"], row["pixels"]
    for row in table("Paired-series.csv"):
        for model, dims in (("x5", "11904x5952"), ("x6", "15520x7760")):
            key = "series_" + row["run"], int(row["shot"]) - 1, model
            expected[key] = row[model + "_first_us"], dims
    count = 0
    for row in table("Photo-exposures.csv"):
        run, model = row["run"], row["model"]
        key = run, int(row["index"]), model
        require(expected.pop(key, None) == (row["first_us"], row["pixels"]),
                f"{key} missing, duplicate or mismatched original")
        iso, shutter = int(row["iso"]), int(row["shutter_ns"])
        require(min(iso, shutter) > 0, f"{key} missing EXIF measurement")
        if "_manual" in run:
            require(row["exif_program"] == "1" and iso == 200 and abs(shutter - 10_000_000) <= 1000,
                    f"{key} unexpected ISO or shutter for the manual trial")
        require(int(row["exif_white_balance"]) == int(run.endswith("_fixed_wb")),
                f"{key} unexpected white balance mode")
        count += 1
    require(not expected, "missing EXIF rows")
    return count


def verify_video_samples(rows, takes):
    expected = {(take["take"], m): take["frames"][m] for take in takes for m in ("x5", "x6")}
    count = 0
    for row in rows:
        key = int(row["take"]), row["camera"]
        p = expected.pop(key, None)
        require(p and p["first_frame_us"] == int(row["first_us"])
                and p["frame_count"] == int(row["frames"])
                and p["rate_num"] == int(row["rate_num"]) and p["rate_den"] == int(row["rate_den"]),
                f"{key} missing, duplicate or mismatched video exposure summary")
        peak = int(row["max_error_us"])
        require(abs(int(row["last_error_us"])) <= peak
                and 2 * peak * p["rate_num"] < 1_000_000 * p["rate_den"]
                and min(int(row["leading"]), int(row["trailing"])) >= 0
                and 0 < int(row["min_ns"]) <= int(row["max_ns"]) <= 1_000_000_000,
                f"{key} invalid exposure bounds")
        count += p["frame_count"]
    require(not expected, "missing video exposure rows")
    return count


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

    if (root / "Paired-series.csv").exists():
        print(verify_series(table("Paired-series.csv")), "computer-paced pairs checked")
    if (root / "Paired-intervals.csv").exists():
        print(verify_intervals(table("Paired-intervals.csv")), "interval originals checked")
    if (root / "Photo-exposures.csv").exists():
        print(verify_stills(table), "EXIF rows checked against paired timestamps")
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
    if (root / "Video-exposures.csv").exists():
        print(verify_video_samples(table("Video-exposures.csv"), takes), "encoded frames covered by exposure summaries")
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
