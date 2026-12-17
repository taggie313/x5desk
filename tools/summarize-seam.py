"""Report paired per-clip statistics from benchmark-seam.py as Markdown."""
import csv
import itertools
import statistics
import sys


def summarize(rows):
    print("| Clip | Guard | Mode | Pairs | Original MAE | Forced fit MAE | Lower MAE | Detail wins | Bottom wins |")
    print("|---|---|---|---:|---:|---:|---:|---:|---:|")
    for clip, batch in itertools.groupby(rows, lambda r: r["clip"]):
        items = list(batch)
        first = items[0]

        def median(key):
            return statistics.median(float(r[key]) for r in items)

        def wins(metric):
            return sum(float(r["fit_" + metric]) < float(r["raw_" + metric]) for r in items)

        mode = f"{int(first['width'])*2} px @ {float(first['fps']):g}"
        guard = "Premium" if first["guard"] == "5" else "Bare"
        print(f"| {clip} | {guard} | {mode} | {len(items)} | {median('raw_belt_mae'):.2f} "
              f"| {median('fit_belt_mae'):.2f} | {wins('belt_mae')} | {wins('belt_detail')} "
              f"| {wins('bottom_mae')} |")


if __name__ == "__main__":
    with open(sys.argv[1], newline="") as f:
        summarize(csv.DictReader(f))
